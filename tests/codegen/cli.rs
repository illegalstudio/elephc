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
//! - The `test_cli_wasm_*` section compiles PHP fixtures to wasm32-wasi modules and runs
//!   them under Node, declaring the EIR opcodes each program reaches: the wasm capability
//!   inventory cites these tests as its end-to-end evidence.

use crate::support::*;
use elephc::ir::Op;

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

/// `check` analyzes without codegen, legacy option-first invocations get the rewritten
/// command, and `--help` still wins in any position.
#[test]
fn test_cli_check_command_legacy_hint_and_help_anywhere() {
    let dir = make_cli_test_dir("elephc_cli_check");
    fs::write(dir.join("app.php"), "<?php echo 'checked';\n").unwrap();

    let checked = elephc_root_command(&dir)
        .args(["check", "app.php"])
        .output()
        .expect("failed to run elephc check");
    assert!(checked.status.success(), "elephc check failed: {}", String::from_utf8_lossy(&checked.stderr));
    assert!(!dir.join("app").exists(), "check must not produce an executable");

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
    assert!(stdout.contains("check <source-file>"), "{stdout}");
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


// ---------------------------------------------------------------------------
// wasm32-wasi end-to-end coverage (ported from the wasm-target branch): each
// test compiles a PHP fixture to a wasm module, runs it under Node, and
// declares the EIR opcodes the program reaches. The wasm capability inventory
// (src/codegen_wasm/inventory) cites these tests as evidence.
// ---------------------------------------------------------------------------

const ABANDONED_BINDING_PHP: &str = r##"<?php
// `$q` holds a heap string, then is rebound to an int. Its slot keeps the string's storage
// type, so the frame epilogue still walks it — and the pointer left there belongs to `$r`.
function probe(int $n): string
{
    $q = "a" . $n;
    $r = $q;
    $q = 1;
    return $r . "|" . $q;
}

echo probe(7), "\n";
echo probe(8), "\n";

// The same shape through a loop, where the slot is written on every iteration.
function repeated(int $rounds): string
{
    $out = "";
    for ($i = 0; $i < $rounds; $i++) {
        $held = "v" . $i;
        $kept = $held;
        // `(int)`: `$i++` types the counter `int|float`, which the checker will not rebind a
        // string slot to; the rebinding to an int is what this probe is about.
        $held = (int) $i;
        $out = $out . $kept . ":" . $held . " ";
    }
    return $out;
}

echo repeated(3), "\n";
"##;
const ARRAY_MAP_EXPECTED: &str = "2,4,6;<1><2><3>;<a>|<bb>|<ccc>;[];3\n";
const ARRAY_MAP_SOURCE: &str = r##"<?php
$double = function (mixed $x): mixed { return $x * 2; };
$label  = function (mixed $x): string { return "<" . $x . ">"; };
$xs = [1, 2, 3];
echo implode(",", array_map($double, $xs)), ";";
echo implode("", array_map($label, $xs)), ";";
$words = ["a", "bb", "ccc"];
echo implode("|", array_map($label, $words)), ";";
$empty = [];
echo "[", implode(",", array_map($double, $empty)), "]", ";";
echo count(array_map($double, $xs)), "\n";
"##;
const ARRAY_PARITY_PHP: &str = r##"<?php
function yes_no(bool $flag): string
{
    return $flag ? "yes" : "no";
}

function render(array $rows): string
{
    $parts = [];
    foreach ($rows as $key => $value) {
        $parts[] = $key . "=" . $value;
    }
    return implode(",", $parts);
}

// `array_is_list` reads the insertion ORDER, not the key set: the second array holds the keys
// 0 and 1 of a two-element list and is still not one.
$named = ["first" => 1, "second" => 2];
$reordered = [1 => "b", 0 => "a"];
echo "is_list named: ", yes_no(array_is_list($named)), "\n";
echo "is_list reordered: ", yes_no(array_is_list($reordered)), "\n";

// The two edges come back in the key's own kind, and `null` — not `false` — for an empty array.
$ages = ["ada" => 36, "linus" => 54, "grace" => 45];
echo "first: ", array_key_first($ages), "\n";
echo "last: ", array_key_last($ages), "\n";

// `array_replace` keeps the LEFT key order and appends only genuinely new keys.
$base = ["host" => "localhost", "port" => 80, "tls" => 0];
$override = ["port" => 443, "tls" => 1, "sni" => "example.test"];
echo "replace: ", render(array_replace($base, $override)), "\n";

// The `_assoc` set operations compare the KEY and the VALUE, and php renders the values as
// strings before comparing: 1 and "1" are equal, while 0 and "0.0" are not.
$left = ["a" => 1, "b" => 2, "c" => 0];
$right = ["a" => "1", "b" => 9, "c" => "0.0"];
echo "diff_assoc: ", render(array_diff_assoc($left, $right)), "\n";
echo "intersect_assoc: ", render(array_intersect_assoc($left, $right)), "\n";
"##;
const ARRAY_REBUILD_PHP: &str = r##"<?php
echo "pad: ";
foreach (array_pad([1, 2], 5, 9) as $v) { echo $v, " "; }
echo "\n";

echo "pad left: ";
foreach (array_pad([1, 2], -5, 9) as $v) { echo $v, " "; }
echo "\n";

echo "unique: ";
foreach (array_unique([1, 2, 2, 3, 3, 4]) as $v) { echo $v, " "; }
echo "\n";

// Heterogeneous rows, which is the shape `array_column` answers `array<mixed>` for —
// a homogeneous one narrows to `array<string>`, which this target refuses because it
// would have to build string slots rather than cells.
$rows = [["name" => "Ada", "score" => 10], ["name" => "Linus", "score" => 12]];
echo "column: ";
foreach (array_column($rows, "name") as $v) { echo $v, " "; }
echo "\n";

echo "reverse: ";
foreach (array_reverse(["a", "b", "c"]) as $v) { echo $v, " "; }
echo "\n";

$queue = [10, 20, 30, 40, 50];
$removed = array_splice($queue, 1, 2, [21, 22, 23]);
echo "splice ints: ";
foreach ($queue as $v) { echo $v, " "; }
echo "(removed " . count($removed) . ")\n";

$words = ["alpha", "beta", "gamma", "delta"];
$cut = array_splice($words, 1, 2, ["BETA"]);
echo "splice words: " . implode(", ", $words) . " (removed " . implode(", ", $cut) . ")\n";

function prepend_all(array &$target): void
{
    array_unshift($target, 1, 2);
}
$counts = [100, 200];
prepend_all($counts);
echo "unshifted: " . implode(",", $counts) . "\n";
"##;
const ARRAY_SEARCH_EXPECTED: &str = r##"1||0|2|1|0||1|1|||0|1|
"##;
const ARRAY_SEARCH_SOURCE: &str = r##"<?php
function p(mixed $m): void { echo implode("", [$m]), "|"; }
$i = [10, 20, 30]; $s = ["a", "10", "b"]; $f = [1.5, 2.5]; $e = [];
p(array_search(20, $i)); p(array_search(99, $i)); p(array_search(10, $i)); p(array_search(30, $i));
p(array_search("1e1", $s)); p(array_search("a", $s)); p(array_search("z", $s)); p(array_search(" 10", $s));
p(array_search(2.5, $f)); p(array_search(9.5, $f));
p(array_search(1, $e));
p(array_search(1, [1.0, 2.0])); p(array_search(2.0, [1, 2]));
echo "\n";
"##;
const ASSOC_KEYS_EXPECTED: &str = "host=local;port=8080;debug=1;|a11,b01,c11,d11,e11,zz00,011,711,00,|11|11|000,111,201,311,400,|1=>a 2=> 3=>c |p:1.5 q:-0.25 |3732\n";
const ASSOC_KEYS_SOURCE: &str = r##"<?php
$conf = ["host" => "local", "port" => 8080, "debug" => true];
foreach ($conf as $k => $v) { echo $k, "=", $v, ";"; }
echo "|";
$h = ["a" => 1, "b" => null, "c" => 0, "d" => "", "e" => false, "0" => "zero", "7" => "seven"];
foreach (["a","b","c","d","e","zz","0","7",""] as $k) {
  echo $k, isset($h[$k]) ? "1" : "0", array_key_exists($k, $h) ? "1" : "0", ",";
}
echo "|", isset($h[0]) ? "1" : "0", array_key_exists(0, $h) ? "1" : "0";
echo "|", isset($h[7]) ? "1" : "0", array_key_exists(7, $h) ? "1" : "0";
echo "|";
$n = [1 => "a", 2 => null, 3 => "c"];
foreach ([0,1,2,3,4] as $i) { echo $i, isset($n[$i]) ? "1" : "0", array_key_exists($i, $n) ? "1" : "0", ","; }
echo "|";
foreach ($n as $key => $val) { echo $key, "=>", $val, " "; }
echo "|";
$f = ["p" => 1.5, "q" => -0.25];
foreach ($f as $key => $val) { echo $key, ":", $val, " "; }
echo "|", count($conf), count($h), count($n), count($f), "\n";
"##;
const CALL_OPERAND_OWNER_PHP: &str = r##"<?php
$a = [1, 2, 3];
echo array_sum($a), "\n";
echo count($a), "\n";

$total = 0;
$size = 0;
for ($i = 0; $i < 100; $i++) {
    $row = [$i % 10];
    $total += array_sum($row);
    $size += count($row);
}
echo $total, " ", $size, "\n";
"##;
const CLASS_RELATIONS_PHP: &str = r##"<?php
trait Auditable {}

class Cart implements Countable {
    use Auditable;

    private array $items = [];

    public function add(string $item): void {
        $this->items[] = $item;
    }

    public function count(): int {
        return count($this->items);
    }
}

$cart = new Cart();
$cart->add("apple");
$cart->add("bread");
echo "items: " . count($cart) . PHP_EOL;

echo "Cart interfaces:" . PHP_EOL;
foreach (class_implements("Cart") as $name => $value) {
    echo "- " . $name . " => " . $value . PHP_EOL;
}
echo "Cart traits:" . PHP_EOL;
foreach (class_uses("Cart") as $name => $value) {
    echo "- " . $name . " => " . $value . PHP_EOL;
}

class Stale extends RuntimeException {}

echo "Stale parents:" . PHP_EOL;
foreach (class_parents("Stale") as $name => $value) {
    echo "- " . $name . " => " . $value . PHP_EOL;
}
"##;
const CLOCK_PROBE: &str = r#"<?php
// The clock has to be real, so the test is on the SHAPE and on agreement with a second
// reading, never on a fixed value.
$t = time();
echo "time_is_int=", is_int($t) ? "y" : "n", "\n";
echo "time_plausible=", ($t > 1700000000 && $t < 4000000000) ? "y" : "n", "\n";

$f = microtime(true);
echo "float_is_float=", is_float($f) ? "y" : "n", "\n";
echo "float_near_time=", ($f - $t > -5 && $f - $t < 5) ? "y" : "n", "\n";

$s = microtime();
echo "string_is_string=", is_string($s) ? "y" : "n", "\n";
echo "string_len=", strlen($s), "\n";
echo "string_head=", substr($s, 0, 2), "\n";
echo "string_space_at=", strpos($s, " "), "\n";

// The two halves of the string form agree with the other two calls.
$parts = explode(" ", $s);
echo "parts=", count($parts), "\n";
$secs = (int) $parts[1];
echo "secs_match=", ($secs - $t > -5 && $secs - $t < 5) ? "y" : "n", "\n";
echo "frac_digits=", strlen($parts[0]) - 2, "\n";

// Monotonic enough: a later reading is not earlier.
$t2 = time();
echo "nondecreasing=", ($t2 >= $t) ? "y" : "n", "\n";
"#;
const CLONE_EXPECTED: &str = "12,92;first,second;first;42,42;0,7;2,3;5orig,105copied;99\n";
const CLONE_SOURCE: &str = r##"<?php
// The copy is its own object: writing a scalar property on one must not show on the other.
class Point { public int $x = 1; public int $y = 2; }
$a = new Point();
$b = clone $a;
$b->x = 9;
echo $a->x, $a->y, ",", $b->x, $b->y, ";";

// A STRING property. Both objects hold it, and the release of one must not free what the
// other still points at.
class Named { public string $name = "start"; public int $n = 0; }
$p = new Named();
$p->name = "first" . "";
$q = clone $p;
$q->name = "second";
echo $p->name, ",", $q->name, ";";
unset($q);
echo $p->name, ";";

// An OBJECT property is SHARED by a shallow clone — php copies the reference, not the object.
class Holder { public ?Point $inner = null; public int $tag = 0; }
$h = new Holder();
$h->inner = new Point();
$k = clone $h;
$k->inner->x = 42;
echo $h->inner->x, ",", $k->inner->x, ";";
$k->tag = 7;
echo $h->tag, ",", $k->tag, ";";

// An ARRAY property is copy-on-write: the clone shares it until one of them writes.
class Bag { public array $items = []; }
$g = new Bag();
$g->items[] = 1;
$g->items[] = 2;
$i = clone $g;
$i->items[] = 3;
echo count($g->items), ",", count($i->items), ";";

// `__clone()` runs on the COPY, after the values are in place.
class Tracked {
    public int $id = 0;
    public string $note = "orig";
    public function __clone(): void {
        $this->id = $this->id + 100;
        $this->note = "copied";
    }
}
$t = new Tracked();
$t->id = 5;
$u = clone $t;
echo $t->id, $t->note, ",", $u->id, $u->note, ";";

// Cloning in a loop: the copies must be reclaimed, not accumulated.
$last = 0;
for ($j = 0; $j < 100; $j++) {
    $c = clone $a;
    $c->x = $j;
    $last = $c->x;
}
echo $last, "\n";
"##;
const DECLARED_ARRAY_WRITES_PHP: &str = r##"<?php
class Bag
{
    private array $items = [];

    public function add(string $item): void
    {
        $this->items[] = $item;
    }

    public function put(string $key, int $value): void
    {
        $this->items[$key] = $value;
    }

    public function all(): array
    {
        return $this->items;
    }
}

function collect(array $seed): array
{
    $seed[] = "tail";
    $seed["k"] = "v";
    return $seed;
}

function grow(array &$list): void
{
    $list[] = count($list);
}

$bag = new Bag();
$bag->add("a");
$bag->add("b");
$bag->put("n", 3);
echo count($bag->all()), "\n";
echo implode(",", collect(["x", "y"])), "\n";
$list = [1, 2];
grow($list);
grow($list);
echo implode(" ", $list), "\n";
echo implode(",", array_keys(collect([]))), "\n";

$kept = new Bag();
$kept->add("p");
$snapshot = $kept->all();
$kept->add("q");
echo count($kept->all()), " ", count($snapshot), "\n";

$letters = new Bag();
foreach (["a", "b", "c"] as $letter) {
    $letters->add($letter);
}
echo implode(",", $letters->all()), "\n";
"##;
const DYNAMIC_PROPERTY_EXPECTED: &str = "7;y;n;5;3;9;4;y;n\n";
const DYNAMIC_PROPERTY_MISS_SOURCE: &str = r##"<?php
#[AllowDynamicProperties]
class C {}
$c = new C();
echo "[", $c->missing, "]\n";
"##;
const DYNAMIC_PROPERTY_PATHS_EXPECTED: &str = "11;22;33;44;55,55;66,66\n";
const DYNAMIC_PROPERTY_PATHS_SOURCE: &str = r##"<?php
#[\AllowDynamicProperties]
class Bag {}

$n = "k" . strlen("x");   // "k1", computed so no constant folding can see it

// 1. literal write, literal read
$a = new Bag();
$a->k1 = 11;
echo $a->k1, ";";

// 2. literal write, DYNAMIC read
$b = new Bag();
$b->k1 = 22;
echo $b->$n, ";";

// 3. DYNAMIC write, literal read
$c = new Bag();
$c->$n = 33;
echo $c->k1, ";";

// 4. DYNAMIC write, DYNAMIC read
$d = new Bag();
$d->$n = 44;
echo $d->$n, ";";

// 5. the same four on stdClass
$e = new stdClass();
$e->k1 = 55;
echo $e->k1, ",", $e->$n, ";";
$f = new stdClass();
$f->$n = 66;
echo $f->k1, ",", $f->$n, "\n";
"##;
const DYNAMIC_PROPERTY_SOURCE: &str = r##"<?php
#[\AllowDynamicProperties]
class Bag {}

$b = new Bag();
$k = "a" . strlen("xy");
$b->$k = 7;
echo $b->$k, ";";
echo isset($b->$k) ? "y" : "n", ";";
$j = "b" . strlen("xyz");
echo isset($b->$j) ? "y" : "n", ";";
$b->$j = 5;
echo $b->$j, ";";
// A literal name on the same class, read back dynamically.
$b->lit = 3;
$n = "lit";
echo $b->$n, ";";
// Overwrite.
$b->$k = 9;
echo $b->$k, ";";
// stdClass, whose every property is dynamic.
$o = new stdClass();
$p = "z" . strlen("q");
$o->$p = 4;
echo $o->$p, ";";
echo isset($o->$p) ? "y" : "n", ";";
echo isset($o->missing) ? "y" : "n", "\n";
"##;
const ENUM_EXPECTED: &str = "HSC;Hearts,Spades;11;Low,On,Off;S,same,diff;Clubs=C;id\n";
const ENUM_SOURCE: &str = r##"<?php
enum Suit: string {
    case Hearts = "H";
    case Spades = "S";
    case Clubs = "C";
}
enum Level: int {
    case Low = 1;
    case High = 10;
}
enum Flag {
    case On;
    case Off;
}
echo Suit::Hearts->value, Suit::Spades->value, Suit::Clubs->value, ";";
echo Suit::Hearts->name, ",", Suit::Spades->name, ";";
echo Level::Low->value + Level::High->value, ";";
echo Level::Low->name, ",", Flag::On->name, ",", Flag::Off->name, ";";
$s = Suit::Spades;
echo $s->value, ",", $s === Suit::Spades ? "same" : "diff", ",", $s === Suit::Hearts ? "same" : "diff", ";";
function describe(Suit $s): string { return $s->name . "=" . $s->value; }
echo describe(Suit::Clubs), ";";
echo Suit::Hearts === Suit::Hearts ? "id" : "no", "\n";
"##;
const GENERATOR_DELEGATION_EXPECTED: &str =
    "0=start;0=a;1=b;[IR]1=end;|0=a;1=b;(MR)|p;<one>q;<two>tail;valid;done|0=10;1=20;0=30;|0=1;1=2;2=3;a=1;b=2;";
const GENERATOR_DELEGATION_SOURCE: &str = r##"<?php
// `yield from` forwards the INNER generator's keys and values, and the expression itself
// evaluates to the inner's return value.
function inner(): iterable { yield "a"; yield "b"; return "IR"; }
function outer(): iterable {
    yield "start";
    $r = yield from inner();
    echo "[", $r, "]";
    yield "end";
}
foreach (outer() as $k => $v) { echo $k, "=", $v, ";"; }
echo "|";

// Two levels deep: the middle one consumes the inner's return and answers its own.
function middle(): iterable { yield from inner(); return "MR"; }
function top(): iterable { $m = yield from middle(); echo "(", $m, ")"; }
foreach (top() as $k => $v) { echo $k, "=", $v, ";"; }
echo "|";

// A delegation the caller drives BY HAND, and a send() that has to reach the inner's yield.
function echoes(): iterable { $a = yield "p"; echo "<", $a, ">"; $b = yield "q"; echo "<", $b, ">"; }
function wrapper(): iterable { yield from echoes(); yield "tail"; }
$g = wrapper();
echo $g->current(), ";";
echo $g->send("one"), ";";
echo $g->send("two"), ";";
echo $g->valid() ? "valid" : "done", ";";
$g->next();
echo $g->valid() ? "valid" : "done", "|";

// `yield from <array>` is desugared into a foreach before the backend sees it: the keys are the
// ARRAY's own and the outer counter does not move, so the plain yield after it answers 0.
function fromarray(): iterable {
    yield from [10, 20];
    yield 30;
}
foreach (fromarray() as $k => $v) { echo $k, "=", $v, ";"; }
echo "|";

// The same construct written out: a foreach INSIDE a generator, whose cursor has to survive
// every suspension.
function overarray(): iterable {
    foreach ([1, 2, 3] as $v) { yield $v; }
}
foreach (overarray() as $k => $v) { echo $k, "=", $v, ";"; }
function overhash(): iterable {
    foreach (["a" => 1, "b" => 2] as $k => $v) { yield $k => $v; }
}
foreach (overhash() as $k => $v) { echo $k, "=", $v, ";"; }
"##;
const GENERATOR_EXPECTED: &str = "1,3,6,10,15,|a1,a2,a3,|124|0\n";
const GENERATOR_RUNNER: &str = r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#;
const GENERATOR_SOURCE: &str = r##"<?php
// The case the frame exists for: a LOCAL mutated on both sides of a yield inside a LOOP.
// A straight-line body keeps nothing live and would pass with no spilling at all.
function counter(int $limit): iterable {
    $sum = 0;
    for ($i = 1; $i <= $limit; $i++) {
        $sum = $sum + $i;
        yield $sum;
    }
}

foreach (counter(5) as $v) {
    echo $v, ",";
}
echo "|";

// A string local across the yield, and a second generator running interleaved.
function labels(string $prefix): iterable {
    $n = 0;
    while ($n < 3) {
        $n = $n + 1;
        yield $prefix . $n;
    }
}

foreach (labels("a") as $l) {
    echo $l, ",";
}
echo "|";

// Two generators alive at once, each with its own frame.
function nums(int $from): iterable {
    yield $from;
    yield $from + 1;
}
$total = 0;
foreach (nums(10) as $x) {
    foreach (nums(20) as $y) {
        $total = $total + $x + $y;
    }
}
echo $total, "|";

// A generator that yields nothing at all.
function none(): iterable {
    if (false) {
        yield 1;
    }
}
$seen = 0;
foreach (none() as $z) {
    $seen = $seen + 1;
}
echo $seen, "\n";
"##;
const HASH_SORT_EXPECTED: &str = concat!(
    "ksort:ada,bruno,carl,dina;krsort:dina,carl,bruno,ada;",
    "asort:dina,bruno,carl,ada;arsort:ada,bruno,carl,dina;",
    "sorted:ada,bruno,carl,dina;copy:bruno,ada,carl,dina;",
    "keys:|01|9|10|B|a;asort_pairs:y1x2z2;ynyn;name;bool(false)\n",
);
const HASH_SORT_PHP: &str = r##"<?php
$scores = ["bruno" => 7, "ada" => 9, "carl" => 7, "dina" => 4];
$asEntered = $scores;

$a = $scores; ksort($a);  echo "ksort:", implode(",", array_keys($a)), ";";
$b = $scores; krsort($b); echo "krsort:", implode(",", array_keys($b)), ";";
$c = $scores; asort($c);  echo "asort:", implode(",", array_keys($c)), ";";
$d = $scores; arsort($d); echo "arsort:", implode(",", array_keys($d)), ";";

// The copy taken before the sort keeps the original order: php separates on write.
ksort($scores);
echo "sorted:", implode(",", array_keys($scores)), ";";
echo "copy:", implode(",", array_keys($asEntered)), ";";

// Key order is `zend_compare`, not "integers first".
$mixed = ["01" => 1, "9" => 2, "10" => 3, "a" => 4, "B" => 5, "" => 6];
ksort($mixed);
echo "keys:", implode("|", array_keys($mixed)), ";";

// Values keep their keys, and equal values keep their entry order.
$pairs = ["x" => 2, "y" => 1, "z" => 2];
asort($pairs);
$out = "";
foreach ($pairs as $k => $v) { $out = $out . $k . $v; }
echo "asort_pairs:", $out, ";";

// in_array / array_search over a hash walk the VALUES; the search answers the KEY.
$user = ["name" => "Alice", "role" => "admin", "age" => 30];
echo in_array("Alice", $user) ? "y" : "n";
echo in_array("nope", $user) ? "y" : "n";
echo in_array("30", $user) ? "y" : "n";
echo in_array("30", $user, true) ? "y" : "n";
echo ";", array_search("Alice", $user), ";";
var_dump(array_search("nope", $user));
"##;
const INDEXED_ISSET_EXPECTED: &str = "yynn;yn;n;yny,y;yn;yn;yn;3;20,-1\n";
const INDEXED_ISSET_SOURCE: &str = r##"<?php
// Bounds, both ends, and the negative index php answers false for.
$a = [10, 20, 30];
echo isset($a[0]) ? "y" : "n";
echo isset($a[2]) ? "y" : "n";
echo isset($a[3]) ? "y" : "n";
echo isset($a[-1]) ? "y" : "n";
echo ";";

// A computed index, so the answer is not folded at compile time.
$i = $argc - 1;
echo isset($a[$i]) ? "y" : "n", isset($a[$i + 9]) ? "y" : "n", ";";

// An empty array has no offset at all.
$e = [];
echo isset($e[0]) ? "y" : "n", ";";

// A stored NULL is present and still answers false — the half of `isset` that is not a
// bounds test. `array_key_exists` is the other half and answers true.
$m = [1, null, 3];
echo isset($m[0]) ? "y" : "n", isset($m[1]) ? "y" : "n", isset($m[2]) ? "y" : "n";
echo ",", array_key_exists(1, $m) ? "y" : "n", ";";

// Strings, floats and nested arrays as elements.
$s = ["a", "b"];
echo isset($s[1]) ? "y" : "n", isset($s[5]) ? "y" : "n", ";";
$f = [1.5, 2.5];
echo isset($f[1]) ? "y" : "n", isset($f[2]) ? "y" : "n", ";";
$n = [[1], [2]];
echo isset($n[1]) ? "y" : "n", isset($n[7]) ? "y" : "n", ";";

// In a condition and in a loop, which is where it actually appears.
$found = 0;
for ($k = 0; $k < 6; $k++) {
    if (isset($a[$k])) {
        $found = $found + 1;
    }
}
echo $found, ";";

// `??` reads the same question; php answers the element or the default.
echo $a[1] ?? -1, ",", $a[9] ?? -1, "\n";
"##;
const IN_ARRAY_EXPECTED: &str = r##"1010|11100|101|1010|1010|00|
"##;
const IN_ARRAY_SOURCE: &str = r##"<?php
$i = [10, 20, 30];      $e = [];
$s = ["a", "10", "b"];  $f = [1.5, 2.5];
echo in_array(20, $i)?"1":"0", in_array(99, $i)?"1":"0", in_array(20, $i, true)?"1":"0", in_array(20, $e)?"1":"0", "|";
echo in_array("a", $s)?"1":"0", in_array("10", $s)?"1":"0", in_array("1e1", $s)?"1":"0", in_array("1e1", $s, true)?"1":"0", in_array("z", $s)?"1":"0", "|";
echo in_array(" 10", $s)?"1":"0", in_array(" 10", $s, true)?"1":"0", in_array("10.0", $s)?"1":"0", "|";
echo in_array(1.5, $f)?"1":"0", in_array(3.5, $f)?"1":"0", in_array(1.5, $f, true)?"1":"0", in_array(1.5, $e)?"1":"0", "|";
echo in_array(1, [1.0, 2.0])?"1":"0", in_array(1, [1.0, 2.0], true)?"1":"0", in_array(1.0, [1, 2])?"1":"0", in_array(1.0, [1, 2], true)?"1":"0", "|";
echo in_array(3, [1.0, 2.0])?"1":"0", in_array(3.0, [1, 2])?"1":"0", "|";
echo "\n";
"##;
const IPV4_PHP: &str = r##"<?php
echo "loopback:  " . long2ip(2130706433) . "\n";
echo "private:   " . long2ip(3232235777) . "\n";
echo "broadcast: " . long2ip(4294967295) . "\n";

var_dump(ip2long("192.168.1.1"));
var_dump(ip2long("not an address"));

$packed = chr(10) . chr(0) . chr(0) . chr(1);
echo "packed -> " . inet_ntop($packed) . "\n";

var_dump(inet_pton("8.8.8.8"));
"##;
const ISSET_NULLABLE_EXPECTED: &str = "y;n;y;n;n;n;f;e;unset;both;10;y;n\n";
const ISSET_NULLABLE_SOURCE: &str = r##"<?php
class Node {
    public ?Node $next = null;
    public int $n = 5;
    public string $tag = "t";
    public ?string $note = null;
}

function pick(int $k): ?Node { return $k > 0 ? new Node() : null; }

$live = pick(1);
$dead = pick(0);

// isset() straight off a `?Node` local, both arms. php answers false for a null
// receiver and does NOT warn.
echo isset($live->n) ? "y" : "n", ";";
echo isset($dead->n) ? "y" : "n", ";";
echo isset($live->tag) ? "y" : "n", ";";
echo isset($dead->tag) ? "y" : "n", ";";
// A property whose VALUE is null is not set either, on a live receiver.
echo isset($live->note) ? "y" : "n", ";";
echo isset($live->next) ? "y" : "n", ";";
// empty() reads the value through the same probe.
echo empty($live->n) ? "e" : "f", ";";
echo empty($dead->n) ? "e" : "f", ";";
// The negation, and the two combined into one condition.
echo !isset($dead->n) ? "unset" : "set", ";";
echo (isset($live->n) && !isset($dead->n)) ? "both" : "no", ";";
// isset() stored in a variable rather than consumed by a ternary.
$has = isset($live->n);
$lacks = isset($dead->n);
echo $has ? "1" : "0", $lacks ? "1" : "0", ";";
// And with a concrete receiver, which never needed the nullable path.
$plain = new Node();
echo isset($plain->n) ? "y" : "n", ";";
echo isset($plain->note) ? "y" : "n", "\n";
"##;
const ISSET_STATIC_EXPECTED: &str = "n;y;n;y;y;n;y;n;y;y;here;e;f;unset;-1;here;1\n";
const ISSET_STATIC_SOURCE: &str = r##"<?php
class Reg {
    public static ?int $maybe = null;
    public static int $count = 0;
    public static string $name = "r";
    public static ?string $note = null;
    public static $loose;
}

class Child extends Reg {}

// A nullable static holding null is declared but not set.
echo isset(Reg::$maybe) ? "y" : "n", ";";
Reg::$maybe = 4;
echo isset(Reg::$maybe) ? "y" : "n", ";";
Reg::$maybe = null;
echo isset(Reg::$maybe) ? "y" : "n", ";";
// A non-nullable static with a default is always set, zero included.
echo isset(Reg::$count) ? "y" : "n", ";";
echo isset(Reg::$name) ? "y" : "n", ";";
// A nullable string, both ways round.
echo isset(Reg::$note) ? "y" : "n", ";";
Reg::$note = "here";
echo isset(Reg::$note) ? "y" : "n", ";";
// An UNTYPED static gets php's implicit null.
echo isset(Reg::$loose) ? "y" : "n", ";";
Reg::$loose = 1;
echo isset(Reg::$loose) ? "y" : "n", ";";
// A child shares the parent's storage, so it sees the parent's writes.
echo isset(Child::$note) ? "y" : "n", ";";
echo Child::$note, ";";
// empty() over the same slots, and the negation.
echo empty(Reg::$count) ? "e" : "f", ";";
echo empty(Reg::$name) ? "e" : "f", ";";
echo !isset(Reg::$maybe) ? "unset" : "set", ";";
// `??` over a static, which is the other reader of the same probe.
echo Reg::$maybe ?? -1, ";";
echo Reg::$note ?? "none", ";";
// And stored in a variable rather than consumed by a ternary.
$has = isset(Reg::$name);
echo $has ? "1" : "0", "\n";
"##;
const JSON_ENCODE_PHP: &str = r##"<?php
class Money implements JsonSerializable
{
    public int $amountCents;
    public string $currency;
    private string $internalNote = "ignored";

    public function __construct(int $cents, string $currency)
    {
        $this->amountCents = $cents;
        $this->currency = $currency;
    }

    public function jsonSerialize(): mixed
    {
        $major = (int) ($this->amountCents / 100);
        return [
            "currency" => $this->currency,
            "amount"   => $major,
            "cents"    => $this->amountCents - $major * 100,
        ];
    }
}

class Order
{
    public int $id;
    public Money $total;

    public function __construct(int $id, Money $total)
    {
        $this->id = $id;
        $this->total = $total;
    }
}

echo json_encode(new Order(42, new Money(1995, "EUR"))), "\n";
echo json_encode([new Money(100, "USD")]), "\n";
echo json_encode(["a" => new Money(7, "JPY")]), "\n";

echo json_encode("quote\"inside"), "\n";
echo json_encode("slash/inside"), "\n";
echo json_encode("tab\there"), "\n";
echo json_encode("\x01"), "\n";
echo json_encode("caf\u{e9}"), "\n";
echo json_encode("\u{1f600}"), "\n";

echo json_encode([1, 2, 3]), "\n";
echo json_encode([]), "\n";
echo json_encode([5 => "sparse"]), "\n";

// Floats go through serialize_precision = -1 — the fewest digits that read back as the same
// double — with a lower-case exponent, and the switch to scientific happens two decades later
// than `echo`'s does.
echo json_encode(30.5), "\n";
echo json_encode(0.1 + 0.2), "\n";
echo json_encode(1.0 / 3.0), "\n";
echo json_encode(1.0e15), "\n";
echo json_encode(1.0e16), "\n";
echo json_encode(1.0e17), "\n";
echo json_encode(1.0e-5), "\n";
echo json_encode(1.7976931348623157e308), "\n";

// A heterogeneous hash is `mixed`-valued, and every runtime tag it can carry has an answer.
$profile = ["name" => "Alice", "age" => 30, "active" => true, "note" => null, "ratio" => 2.5];
echo json_encode($profile), "\n";

// A key php normalizes to an integer still comes out as a JSON object key.
$codes = [1 => "one", "2" => "two", "01" => "leading"];
echo json_encode($codes), "\n";
"##;
const LIB_PHP: &str = r##"<?php
namespace App\Lib;
function helper(): string { return "from-include"; }
echo "lib ran\n";
"##;
const LOOSE_EQ_EXPECTED: &str = r##"1000000000000000000000000000000000000000011100000001000000000000000000000000111001110000000100000000000000000000000011100111000000010000000000000000000000001110000010000000000000000000000000000000000000000111111000000000000000000100000000000000011111100000000000000000010000000000000001111110000000000000000001000000000000000111111000000000000000000100000000000000011111100000000000000000010000000000000001111110000000000000000001000000000001110000000100000000000000000000000011100000000000001000000000000000000000000000000000000000010000000000000000000000000000000000000000100000000000000000000000000000000000000001000000000000000000000000000000000000000010011000000000000000000000000000000000000101100000000000000000000000000000000000001110000000000000000000000000000000000011111000000000000000000000000000000000001111100000000000000000000000000000000000000001010000000000000000000000000000000000000011000000000000000000000000000000000000011100000000000000000000000000000000000000001000000000000000000000000000000000000000010000000000000000000000000000000000000000100000000000000000000000000000000000000001000000000000000000000000000000000000000010000000000000000111111000000000000000000100000000000000000000000000000000000000001100000000000000000000000000000000000000110000000000000000000000000000000000000000100000000000000000000000000000000000000001000000000000000000000000000000000000000011000000000000000000000000000000000000001100000111000000010000000000000000000000001110011100000001000000000000000000000000111001110000000100000000000000000000000011100000000000000000000000000000000000000001
1001101001|1010100|101|101100|10101
"##;
const LOOSE_EQ_SOURCE: &str = r##"<?php
function s(string $a, string $b): void { echo ($a == $b) ? "1" : "0"; }
function f(float $a, float $b): void { echo ($a == $b) ? "1" : "0"; }
function b(bool $a, bool $b): void { echo ($a == $b) ? "1" : "0"; }
function m(int $a, float $b): void { echo ($a == $b) ? "1" : "0"; }
function n(float $a, int $b): void { echo ($a == $b) ? "1" : "0"; }
s("", "");
s("", "0");
s("", "00");
s("", "0.0");
s("", "abc");
s("", "10");
s("", "1e1");
s("", "10.0");
s("", " 10");
s("", "10 ");
s("", "+10");
s("", "-0");
s("", "0x1A");
s("", "1e400");
s("", "1e500");
s("", "-1e400");
s("", "9223372036854775807");
s("", "9223372036854775808");
s("", "9223372036854775809");
s("", "9.2233720368547758e18");
s("", "9223372036854775808.0");
s("", "-9223372036854775808");
s("", "-9223372036854775809");
s("", "-9.2233720368547758e18");
s("", "18446744073709551616");
s("", "10abc");
s("", " ");
s("", ".5");
s("", "5.");
s("", "1E1");
s("", "0.1");
s("", "1e-1");
s("", "NAN");
s("", "INF");
s("", "007");
s("", "7");
s("", "+0");
s("", "-0.0");
s("", "0e0");
s("", "1e0");
s("0", "");
s("0", "0");
s("0", "00");
s("0", "0.0");
s("0", "abc");
s("0", "10");
s("0", "1e1");
s("0", "10.0");
s("0", " 10");
s("0", "10 ");
s("0", "+10");
s("0", "-0");
s("0", "0x1A");
s("0", "1e400");
s("0", "1e500");
s("0", "-1e400");
s("0", "9223372036854775807");
s("0", "9223372036854775808");
s("0", "9223372036854775809");
s("0", "9.2233720368547758e18");
s("0", "9223372036854775808.0");
s("0", "-9223372036854775808");
s("0", "-9223372036854775809");
s("0", "-9.2233720368547758e18");
s("0", "18446744073709551616");
s("0", "10abc");
s("0", " ");
s("0", ".5");
s("0", "5.");
s("0", "1E1");
s("0", "0.1");
s("0", "1e-1");
s("0", "NAN");
s("0", "INF");
s("0", "007");
s("0", "7");
s("0", "+0");
s("0", "-0.0");
s("0", "0e0");
s("0", "1e0");
s("00", "");
s("00", "0");
s("00", "00");
s("00", "0.0");
s("00", "abc");
s("00", "10");
s("00", "1e1");
s("00", "10.0");
s("00", " 10");
s("00", "10 ");
s("00", "+10");
s("00", "-0");
s("00", "0x1A");
s("00", "1e400");
s("00", "1e500");
s("00", "-1e400");
s("00", "9223372036854775807");
s("00", "9223372036854775808");
s("00", "9223372036854775809");
s("00", "9.2233720368547758e18");
s("00", "9223372036854775808.0");
s("00", "-9223372036854775808");
s("00", "-9223372036854775809");
s("00", "-9.2233720368547758e18");
s("00", "18446744073709551616");
s("00", "10abc");
s("00", " ");
s("00", ".5");
s("00", "5.");
s("00", "1E1");
s("00", "0.1");
s("00", "1e-1");
s("00", "NAN");
s("00", "INF");
s("00", "007");
s("00", "7");
s("00", "+0");
s("00", "-0.0");
s("00", "0e0");
s("00", "1e0");
s("0.0", "");
s("0.0", "0");
s("0.0", "00");
s("0.0", "0.0");
s("0.0", "abc");
s("0.0", "10");
s("0.0", "1e1");
s("0.0", "10.0");
s("0.0", " 10");
s("0.0", "10 ");
s("0.0", "+10");
s("0.0", "-0");
s("0.0", "0x1A");
s("0.0", "1e400");
s("0.0", "1e500");
s("0.0", "-1e400");
s("0.0", "9223372036854775807");
s("0.0", "9223372036854775808");
s("0.0", "9223372036854775809");
s("0.0", "9.2233720368547758e18");
s("0.0", "9223372036854775808.0");
s("0.0", "-9223372036854775808");
s("0.0", "-9223372036854775809");
s("0.0", "-9.2233720368547758e18");
s("0.0", "18446744073709551616");
s("0.0", "10abc");
s("0.0", " ");
s("0.0", ".5");
s("0.0", "5.");
s("0.0", "1E1");
s("0.0", "0.1");
s("0.0", "1e-1");
s("0.0", "NAN");
s("0.0", "INF");
s("0.0", "007");
s("0.0", "7");
s("0.0", "+0");
s("0.0", "-0.0");
s("0.0", "0e0");
s("0.0", "1e0");
s("abc", "");
s("abc", "0");
s("abc", "00");
s("abc", "0.0");
s("abc", "abc");
s("abc", "10");
s("abc", "1e1");
s("abc", "10.0");
s("abc", " 10");
s("abc", "10 ");
s("abc", "+10");
s("abc", "-0");
s("abc", "0x1A");
s("abc", "1e400");
s("abc", "1e500");
s("abc", "-1e400");
s("abc", "9223372036854775807");
s("abc", "9223372036854775808");
s("abc", "9223372036854775809");
s("abc", "9.2233720368547758e18");
s("abc", "9223372036854775808.0");
s("abc", "-9223372036854775808");
s("abc", "-9223372036854775809");
s("abc", "-9.2233720368547758e18");
s("abc", "18446744073709551616");
s("abc", "10abc");
s("abc", " ");
s("abc", ".5");
s("abc", "5.");
s("abc", "1E1");
s("abc", "0.1");
s("abc", "1e-1");
s("abc", "NAN");
s("abc", "INF");
s("abc", "007");
s("abc", "7");
s("abc", "+0");
s("abc", "-0.0");
s("abc", "0e0");
s("abc", "1e0");
s("10", "");
s("10", "0");
s("10", "00");
s("10", "0.0");
s("10", "abc");
s("10", "10");
s("10", "1e1");
s("10", "10.0");
s("10", " 10");
s("10", "10 ");
s("10", "+10");
s("10", "-0");
s("10", "0x1A");
s("10", "1e400");
s("10", "1e500");
s("10", "-1e400");
s("10", "9223372036854775807");
s("10", "9223372036854775808");
s("10", "9223372036854775809");
s("10", "9.2233720368547758e18");
s("10", "9223372036854775808.0");
s("10", "-9223372036854775808");
s("10", "-9223372036854775809");
s("10", "-9.2233720368547758e18");
s("10", "18446744073709551616");
s("10", "10abc");
s("10", " ");
s("10", ".5");
s("10", "5.");
s("10", "1E1");
s("10", "0.1");
s("10", "1e-1");
s("10", "NAN");
s("10", "INF");
s("10", "007");
s("10", "7");
s("10", "+0");
s("10", "-0.0");
s("10", "0e0");
s("10", "1e0");
s("1e1", "");
s("1e1", "0");
s("1e1", "00");
s("1e1", "0.0");
s("1e1", "abc");
s("1e1", "10");
s("1e1", "1e1");
s("1e1", "10.0");
s("1e1", " 10");
s("1e1", "10 ");
s("1e1", "+10");
s("1e1", "-0");
s("1e1", "0x1A");
s("1e1", "1e400");
s("1e1", "1e500");
s("1e1", "-1e400");
s("1e1", "9223372036854775807");
s("1e1", "9223372036854775808");
s("1e1", "9223372036854775809");
s("1e1", "9.2233720368547758e18");
s("1e1", "9223372036854775808.0");
s("1e1", "-9223372036854775808");
s("1e1", "-9223372036854775809");
s("1e1", "-9.2233720368547758e18");
s("1e1", "18446744073709551616");
s("1e1", "10abc");
s("1e1", " ");
s("1e1", ".5");
s("1e1", "5.");
s("1e1", "1E1");
s("1e1", "0.1");
s("1e1", "1e-1");
s("1e1", "NAN");
s("1e1", "INF");
s("1e1", "007");
s("1e1", "7");
s("1e1", "+0");
s("1e1", "-0.0");
s("1e1", "0e0");
s("1e1", "1e0");
s("10.0", "");
s("10.0", "0");
s("10.0", "00");
s("10.0", "0.0");
s("10.0", "abc");
s("10.0", "10");
s("10.0", "1e1");
s("10.0", "10.0");
s("10.0", " 10");
s("10.0", "10 ");
s("10.0", "+10");
s("10.0", "-0");
s("10.0", "0x1A");
s("10.0", "1e400");
s("10.0", "1e500");
s("10.0", "-1e400");
s("10.0", "9223372036854775807");
s("10.0", "9223372036854775808");
s("10.0", "9223372036854775809");
s("10.0", "9.2233720368547758e18");
s("10.0", "9223372036854775808.0");
s("10.0", "-9223372036854775808");
s("10.0", "-9223372036854775809");
s("10.0", "-9.2233720368547758e18");
s("10.0", "18446744073709551616");
s("10.0", "10abc");
s("10.0", " ");
s("10.0", ".5");
s("10.0", "5.");
s("10.0", "1E1");
s("10.0", "0.1");
s("10.0", "1e-1");
s("10.0", "NAN");
s("10.0", "INF");
s("10.0", "007");
s("10.0", "7");
s("10.0", "+0");
s("10.0", "-0.0");
s("10.0", "0e0");
s("10.0", "1e0");
s(" 10", "");
s(" 10", "0");
s(" 10", "00");
s(" 10", "0.0");
s(" 10", "abc");
s(" 10", "10");
s(" 10", "1e1");
s(" 10", "10.0");
s(" 10", " 10");
s(" 10", "10 ");
s(" 10", "+10");
s(" 10", "-0");
s(" 10", "0x1A");
s(" 10", "1e400");
s(" 10", "1e500");
s(" 10", "-1e400");
s(" 10", "9223372036854775807");
s(" 10", "9223372036854775808");
s(" 10", "9223372036854775809");
s(" 10", "9.2233720368547758e18");
s(" 10", "9223372036854775808.0");
s(" 10", "-9223372036854775808");
s(" 10", "-9223372036854775809");
s(" 10", "-9.2233720368547758e18");
s(" 10", "18446744073709551616");
s(" 10", "10abc");
s(" 10", " ");
s(" 10", ".5");
s(" 10", "5.");
s(" 10", "1E1");
s(" 10", "0.1");
s(" 10", "1e-1");
s(" 10", "NAN");
s(" 10", "INF");
s(" 10", "007");
s(" 10", "7");
s(" 10", "+0");
s(" 10", "-0.0");
s(" 10", "0e0");
s(" 10", "1e0");
s("10 ", "");
s("10 ", "0");
s("10 ", "00");
s("10 ", "0.0");
s("10 ", "abc");
s("10 ", "10");
s("10 ", "1e1");
s("10 ", "10.0");
s("10 ", " 10");
s("10 ", "10 ");
s("10 ", "+10");
s("10 ", "-0");
s("10 ", "0x1A");
s("10 ", "1e400");
s("10 ", "1e500");
s("10 ", "-1e400");
s("10 ", "9223372036854775807");
s("10 ", "9223372036854775808");
s("10 ", "9223372036854775809");
s("10 ", "9.2233720368547758e18");
s("10 ", "9223372036854775808.0");
s("10 ", "-9223372036854775808");
s("10 ", "-9223372036854775809");
s("10 ", "-9.2233720368547758e18");
s("10 ", "18446744073709551616");
s("10 ", "10abc");
s("10 ", " ");
s("10 ", ".5");
s("10 ", "5.");
s("10 ", "1E1");
s("10 ", "0.1");
s("10 ", "1e-1");
s("10 ", "NAN");
s("10 ", "INF");
s("10 ", "007");
s("10 ", "7");
s("10 ", "+0");
s("10 ", "-0.0");
s("10 ", "0e0");
s("10 ", "1e0");
s("+10", "");
s("+10", "0");
s("+10", "00");
s("+10", "0.0");
s("+10", "abc");
s("+10", "10");
s("+10", "1e1");
s("+10", "10.0");
s("+10", " 10");
s("+10", "10 ");
s("+10", "+10");
s("+10", "-0");
s("+10", "0x1A");
s("+10", "1e400");
s("+10", "1e500");
s("+10", "-1e400");
s("+10", "9223372036854775807");
s("+10", "9223372036854775808");
s("+10", "9223372036854775809");
s("+10", "9.2233720368547758e18");
s("+10", "9223372036854775808.0");
s("+10", "-9223372036854775808");
s("+10", "-9223372036854775809");
s("+10", "-9.2233720368547758e18");
s("+10", "18446744073709551616");
s("+10", "10abc");
s("+10", " ");
s("+10", ".5");
s("+10", "5.");
s("+10", "1E1");
s("+10", "0.1");
s("+10", "1e-1");
s("+10", "NAN");
s("+10", "INF");
s("+10", "007");
s("+10", "7");
s("+10", "+0");
s("+10", "-0.0");
s("+10", "0e0");
s("+10", "1e0");
s("-0", "");
s("-0", "0");
s("-0", "00");
s("-0", "0.0");
s("-0", "abc");
s("-0", "10");
s("-0", "1e1");
s("-0", "10.0");
s("-0", " 10");
s("-0", "10 ");
s("-0", "+10");
s("-0", "-0");
s("-0", "0x1A");
s("-0", "1e400");
s("-0", "1e500");
s("-0", "-1e400");
s("-0", "9223372036854775807");
s("-0", "9223372036854775808");
s("-0", "9223372036854775809");
s("-0", "9.2233720368547758e18");
s("-0", "9223372036854775808.0");
s("-0", "-9223372036854775808");
s("-0", "-9223372036854775809");
s("-0", "-9.2233720368547758e18");
s("-0", "18446744073709551616");
s("-0", "10abc");
s("-0", " ");
s("-0", ".5");
s("-0", "5.");
s("-0", "1E1");
s("-0", "0.1");
s("-0", "1e-1");
s("-0", "NAN");
s("-0", "INF");
s("-0", "007");
s("-0", "7");
s("-0", "+0");
s("-0", "-0.0");
s("-0", "0e0");
s("-0", "1e0");
s("0x1A", "");
s("0x1A", "0");
s("0x1A", "00");
s("0x1A", "0.0");
s("0x1A", "abc");
s("0x1A", "10");
s("0x1A", "1e1");
s("0x1A", "10.0");
s("0x1A", " 10");
s("0x1A", "10 ");
s("0x1A", "+10");
s("0x1A", "-0");
s("0x1A", "0x1A");
s("0x1A", "1e400");
s("0x1A", "1e500");
s("0x1A", "-1e400");
s("0x1A", "9223372036854775807");
s("0x1A", "9223372036854775808");
s("0x1A", "9223372036854775809");
s("0x1A", "9.2233720368547758e18");
s("0x1A", "9223372036854775808.0");
s("0x1A", "-9223372036854775808");
s("0x1A", "-9223372036854775809");
s("0x1A", "-9.2233720368547758e18");
s("0x1A", "18446744073709551616");
s("0x1A", "10abc");
s("0x1A", " ");
s("0x1A", ".5");
s("0x1A", "5.");
s("0x1A", "1E1");
s("0x1A", "0.1");
s("0x1A", "1e-1");
s("0x1A", "NAN");
s("0x1A", "INF");
s("0x1A", "007");
s("0x1A", "7");
s("0x1A", "+0");
s("0x1A", "-0.0");
s("0x1A", "0e0");
s("0x1A", "1e0");
s("1e400", "");
s("1e400", "0");
s("1e400", "00");
s("1e400", "0.0");
s("1e400", "abc");
s("1e400", "10");
s("1e400", "1e1");
s("1e400", "10.0");
s("1e400", " 10");
s("1e400", "10 ");
s("1e400", "+10");
s("1e400", "-0");
s("1e400", "0x1A");
s("1e400", "1e400");
s("1e400", "1e500");
s("1e400", "-1e400");
s("1e400", "9223372036854775807");
s("1e400", "9223372036854775808");
s("1e400", "9223372036854775809");
s("1e400", "9.2233720368547758e18");
s("1e400", "9223372036854775808.0");
s("1e400", "-9223372036854775808");
s("1e400", "-9223372036854775809");
s("1e400", "-9.2233720368547758e18");
s("1e400", "18446744073709551616");
s("1e400", "10abc");
s("1e400", " ");
s("1e400", ".5");
s("1e400", "5.");
s("1e400", "1E1");
s("1e400", "0.1");
s("1e400", "1e-1");
s("1e400", "NAN");
s("1e400", "INF");
s("1e400", "007");
s("1e400", "7");
s("1e400", "+0");
s("1e400", "-0.0");
s("1e400", "0e0");
s("1e400", "1e0");
s("1e500", "");
s("1e500", "0");
s("1e500", "00");
s("1e500", "0.0");
s("1e500", "abc");
s("1e500", "10");
s("1e500", "1e1");
s("1e500", "10.0");
s("1e500", " 10");
s("1e500", "10 ");
s("1e500", "+10");
s("1e500", "-0");
s("1e500", "0x1A");
s("1e500", "1e400");
s("1e500", "1e500");
s("1e500", "-1e400");
s("1e500", "9223372036854775807");
s("1e500", "9223372036854775808");
s("1e500", "9223372036854775809");
s("1e500", "9.2233720368547758e18");
s("1e500", "9223372036854775808.0");
s("1e500", "-9223372036854775808");
s("1e500", "-9223372036854775809");
s("1e500", "-9.2233720368547758e18");
s("1e500", "18446744073709551616");
s("1e500", "10abc");
s("1e500", " ");
s("1e500", ".5");
s("1e500", "5.");
s("1e500", "1E1");
s("1e500", "0.1");
s("1e500", "1e-1");
s("1e500", "NAN");
s("1e500", "INF");
s("1e500", "007");
s("1e500", "7");
s("1e500", "+0");
s("1e500", "-0.0");
s("1e500", "0e0");
s("1e500", "1e0");
s("-1e400", "");
s("-1e400", "0");
s("-1e400", "00");
s("-1e400", "0.0");
s("-1e400", "abc");
s("-1e400", "10");
s("-1e400", "1e1");
s("-1e400", "10.0");
s("-1e400", " 10");
s("-1e400", "10 ");
s("-1e400", "+10");
s("-1e400", "-0");
s("-1e400", "0x1A");
s("-1e400", "1e400");
s("-1e400", "1e500");
s("-1e400", "-1e400");
s("-1e400", "9223372036854775807");
s("-1e400", "9223372036854775808");
s("-1e400", "9223372036854775809");
s("-1e400", "9.2233720368547758e18");
s("-1e400", "9223372036854775808.0");
s("-1e400", "-9223372036854775808");
s("-1e400", "-9223372036854775809");
s("-1e400", "-9.2233720368547758e18");
s("-1e400", "18446744073709551616");
s("-1e400", "10abc");
s("-1e400", " ");
s("-1e400", ".5");
s("-1e400", "5.");
s("-1e400", "1E1");
s("-1e400", "0.1");
s("-1e400", "1e-1");
s("-1e400", "NAN");
s("-1e400", "INF");
s("-1e400", "007");
s("-1e400", "7");
s("-1e400", "+0");
s("-1e400", "-0.0");
s("-1e400", "0e0");
s("-1e400", "1e0");
s("9223372036854775807", "");
s("9223372036854775807", "0");
s("9223372036854775807", "00");
s("9223372036854775807", "0.0");
s("9223372036854775807", "abc");
s("9223372036854775807", "10");
s("9223372036854775807", "1e1");
s("9223372036854775807", "10.0");
s("9223372036854775807", " 10");
s("9223372036854775807", "10 ");
s("9223372036854775807", "+10");
s("9223372036854775807", "-0");
s("9223372036854775807", "0x1A");
s("9223372036854775807", "1e400");
s("9223372036854775807", "1e500");
s("9223372036854775807", "-1e400");
s("9223372036854775807", "9223372036854775807");
s("9223372036854775807", "9223372036854775808");
s("9223372036854775807", "9223372036854775809");
s("9223372036854775807", "9.2233720368547758e18");
s("9223372036854775807", "9223372036854775808.0");
s("9223372036854775807", "-9223372036854775808");
s("9223372036854775807", "-9223372036854775809");
s("9223372036854775807", "-9.2233720368547758e18");
s("9223372036854775807", "18446744073709551616");
s("9223372036854775807", "10abc");
s("9223372036854775807", " ");
s("9223372036854775807", ".5");
s("9223372036854775807", "5.");
s("9223372036854775807", "1E1");
s("9223372036854775807", "0.1");
s("9223372036854775807", "1e-1");
s("9223372036854775807", "NAN");
s("9223372036854775807", "INF");
s("9223372036854775807", "007");
s("9223372036854775807", "7");
s("9223372036854775807", "+0");
s("9223372036854775807", "-0.0");
s("9223372036854775807", "0e0");
s("9223372036854775807", "1e0");
s("9223372036854775808", "");
s("9223372036854775808", "0");
s("9223372036854775808", "00");
s("9223372036854775808", "0.0");
s("9223372036854775808", "abc");
s("9223372036854775808", "10");
s("9223372036854775808", "1e1");
s("9223372036854775808", "10.0");
s("9223372036854775808", " 10");
s("9223372036854775808", "10 ");
s("9223372036854775808", "+10");
s("9223372036854775808", "-0");
s("9223372036854775808", "0x1A");
s("9223372036854775808", "1e400");
s("9223372036854775808", "1e500");
s("9223372036854775808", "-1e400");
s("9223372036854775808", "9223372036854775807");
s("9223372036854775808", "9223372036854775808");
s("9223372036854775808", "9223372036854775809");
s("9223372036854775808", "9.2233720368547758e18");
s("9223372036854775808", "9223372036854775808.0");
s("9223372036854775808", "-9223372036854775808");
s("9223372036854775808", "-9223372036854775809");
s("9223372036854775808", "-9.2233720368547758e18");
s("9223372036854775808", "18446744073709551616");
s("9223372036854775808", "10abc");
s("9223372036854775808", " ");
s("9223372036854775808", ".5");
s("9223372036854775808", "5.");
s("9223372036854775808", "1E1");
s("9223372036854775808", "0.1");
s("9223372036854775808", "1e-1");
s("9223372036854775808", "NAN");
s("9223372036854775808", "INF");
s("9223372036854775808", "007");
s("9223372036854775808", "7");
s("9223372036854775808", "+0");
s("9223372036854775808", "-0.0");
s("9223372036854775808", "0e0");
s("9223372036854775808", "1e0");
s("9223372036854775809", "");
s("9223372036854775809", "0");
s("9223372036854775809", "00");
s("9223372036854775809", "0.0");
s("9223372036854775809", "abc");
s("9223372036854775809", "10");
s("9223372036854775809", "1e1");
s("9223372036854775809", "10.0");
s("9223372036854775809", " 10");
s("9223372036854775809", "10 ");
s("9223372036854775809", "+10");
s("9223372036854775809", "-0");
s("9223372036854775809", "0x1A");
s("9223372036854775809", "1e400");
s("9223372036854775809", "1e500");
s("9223372036854775809", "-1e400");
s("9223372036854775809", "9223372036854775807");
s("9223372036854775809", "9223372036854775808");
s("9223372036854775809", "9223372036854775809");
s("9223372036854775809", "9.2233720368547758e18");
s("9223372036854775809", "9223372036854775808.0");
s("9223372036854775809", "-9223372036854775808");
s("9223372036854775809", "-9223372036854775809");
s("9223372036854775809", "-9.2233720368547758e18");
s("9223372036854775809", "18446744073709551616");
s("9223372036854775809", "10abc");
s("9223372036854775809", " ");
s("9223372036854775809", ".5");
s("9223372036854775809", "5.");
s("9223372036854775809", "1E1");
s("9223372036854775809", "0.1");
s("9223372036854775809", "1e-1");
s("9223372036854775809", "NAN");
s("9223372036854775809", "INF");
s("9223372036854775809", "007");
s("9223372036854775809", "7");
s("9223372036854775809", "+0");
s("9223372036854775809", "-0.0");
s("9223372036854775809", "0e0");
s("9223372036854775809", "1e0");
s("9.2233720368547758e18", "");
s("9.2233720368547758e18", "0");
s("9.2233720368547758e18", "00");
s("9.2233720368547758e18", "0.0");
s("9.2233720368547758e18", "abc");
s("9.2233720368547758e18", "10");
s("9.2233720368547758e18", "1e1");
s("9.2233720368547758e18", "10.0");
s("9.2233720368547758e18", " 10");
s("9.2233720368547758e18", "10 ");
s("9.2233720368547758e18", "+10");
s("9.2233720368547758e18", "-0");
s("9.2233720368547758e18", "0x1A");
s("9.2233720368547758e18", "1e400");
s("9.2233720368547758e18", "1e500");
s("9.2233720368547758e18", "-1e400");
s("9.2233720368547758e18", "9223372036854775807");
s("9.2233720368547758e18", "9223372036854775808");
s("9.2233720368547758e18", "9223372036854775809");
s("9.2233720368547758e18", "9.2233720368547758e18");
s("9.2233720368547758e18", "9223372036854775808.0");
s("9.2233720368547758e18", "-9223372036854775808");
s("9.2233720368547758e18", "-9223372036854775809");
s("9.2233720368547758e18", "-9.2233720368547758e18");
s("9.2233720368547758e18", "18446744073709551616");
s("9.2233720368547758e18", "10abc");
s("9.2233720368547758e18", " ");
s("9.2233720368547758e18", ".5");
s("9.2233720368547758e18", "5.");
s("9.2233720368547758e18", "1E1");
s("9.2233720368547758e18", "0.1");
s("9.2233720368547758e18", "1e-1");
s("9.2233720368547758e18", "NAN");
s("9.2233720368547758e18", "INF");
s("9.2233720368547758e18", "007");
s("9.2233720368547758e18", "7");
s("9.2233720368547758e18", "+0");
s("9.2233720368547758e18", "-0.0");
s("9.2233720368547758e18", "0e0");
s("9.2233720368547758e18", "1e0");
s("9223372036854775808.0", "");
s("9223372036854775808.0", "0");
s("9223372036854775808.0", "00");
s("9223372036854775808.0", "0.0");
s("9223372036854775808.0", "abc");
s("9223372036854775808.0", "10");
s("9223372036854775808.0", "1e1");
s("9223372036854775808.0", "10.0");
s("9223372036854775808.0", " 10");
s("9223372036854775808.0", "10 ");
s("9223372036854775808.0", "+10");
s("9223372036854775808.0", "-0");
s("9223372036854775808.0", "0x1A");
s("9223372036854775808.0", "1e400");
s("9223372036854775808.0", "1e500");
s("9223372036854775808.0", "-1e400");
s("9223372036854775808.0", "9223372036854775807");
s("9223372036854775808.0", "9223372036854775808");
s("9223372036854775808.0", "9223372036854775809");
s("9223372036854775808.0", "9.2233720368547758e18");
s("9223372036854775808.0", "9223372036854775808.0");
s("9223372036854775808.0", "-9223372036854775808");
s("9223372036854775808.0", "-9223372036854775809");
s("9223372036854775808.0", "-9.2233720368547758e18");
s("9223372036854775808.0", "18446744073709551616");
s("9223372036854775808.0", "10abc");
s("9223372036854775808.0", " ");
s("9223372036854775808.0", ".5");
s("9223372036854775808.0", "5.");
s("9223372036854775808.0", "1E1");
s("9223372036854775808.0", "0.1");
s("9223372036854775808.0", "1e-1");
s("9223372036854775808.0", "NAN");
s("9223372036854775808.0", "INF");
s("9223372036854775808.0", "007");
s("9223372036854775808.0", "7");
s("9223372036854775808.0", "+0");
s("9223372036854775808.0", "-0.0");
s("9223372036854775808.0", "0e0");
s("9223372036854775808.0", "1e0");
s("-9223372036854775808", "");
s("-9223372036854775808", "0");
s("-9223372036854775808", "00");
s("-9223372036854775808", "0.0");
s("-9223372036854775808", "abc");
s("-9223372036854775808", "10");
s("-9223372036854775808", "1e1");
s("-9223372036854775808", "10.0");
s("-9223372036854775808", " 10");
s("-9223372036854775808", "10 ");
s("-9223372036854775808", "+10");
s("-9223372036854775808", "-0");
s("-9223372036854775808", "0x1A");
s("-9223372036854775808", "1e400");
s("-9223372036854775808", "1e500");
s("-9223372036854775808", "-1e400");
s("-9223372036854775808", "9223372036854775807");
s("-9223372036854775808", "9223372036854775808");
s("-9223372036854775808", "9223372036854775809");
s("-9223372036854775808", "9.2233720368547758e18");
s("-9223372036854775808", "9223372036854775808.0");
s("-9223372036854775808", "-9223372036854775808");
s("-9223372036854775808", "-9223372036854775809");
s("-9223372036854775808", "-9.2233720368547758e18");
s("-9223372036854775808", "18446744073709551616");
s("-9223372036854775808", "10abc");
s("-9223372036854775808", " ");
s("-9223372036854775808", ".5");
s("-9223372036854775808", "5.");
s("-9223372036854775808", "1E1");
s("-9223372036854775808", "0.1");
s("-9223372036854775808", "1e-1");
s("-9223372036854775808", "NAN");
s("-9223372036854775808", "INF");
s("-9223372036854775808", "007");
s("-9223372036854775808", "7");
s("-9223372036854775808", "+0");
s("-9223372036854775808", "-0.0");
s("-9223372036854775808", "0e0");
s("-9223372036854775808", "1e0");
s("-9223372036854775809", "");
s("-9223372036854775809", "0");
s("-9223372036854775809", "00");
s("-9223372036854775809", "0.0");
s("-9223372036854775809", "abc");
s("-9223372036854775809", "10");
s("-9223372036854775809", "1e1");
s("-9223372036854775809", "10.0");
s("-9223372036854775809", " 10");
s("-9223372036854775809", "10 ");
s("-9223372036854775809", "+10");
s("-9223372036854775809", "-0");
s("-9223372036854775809", "0x1A");
s("-9223372036854775809", "1e400");
s("-9223372036854775809", "1e500");
s("-9223372036854775809", "-1e400");
s("-9223372036854775809", "9223372036854775807");
s("-9223372036854775809", "9223372036854775808");
s("-9223372036854775809", "9223372036854775809");
s("-9223372036854775809", "9.2233720368547758e18");
s("-9223372036854775809", "9223372036854775808.0");
s("-9223372036854775809", "-9223372036854775808");
s("-9223372036854775809", "-9223372036854775809");
s("-9223372036854775809", "-9.2233720368547758e18");
s("-9223372036854775809", "18446744073709551616");
s("-9223372036854775809", "10abc");
s("-9223372036854775809", " ");
s("-9223372036854775809", ".5");
s("-9223372036854775809", "5.");
s("-9223372036854775809", "1E1");
s("-9223372036854775809", "0.1");
s("-9223372036854775809", "1e-1");
s("-9223372036854775809", "NAN");
s("-9223372036854775809", "INF");
s("-9223372036854775809", "007");
s("-9223372036854775809", "7");
s("-9223372036854775809", "+0");
s("-9223372036854775809", "-0.0");
s("-9223372036854775809", "0e0");
s("-9223372036854775809", "1e0");
s("-9.2233720368547758e18", "");
s("-9.2233720368547758e18", "0");
s("-9.2233720368547758e18", "00");
s("-9.2233720368547758e18", "0.0");
s("-9.2233720368547758e18", "abc");
s("-9.2233720368547758e18", "10");
s("-9.2233720368547758e18", "1e1");
s("-9.2233720368547758e18", "10.0");
s("-9.2233720368547758e18", " 10");
s("-9.2233720368547758e18", "10 ");
s("-9.2233720368547758e18", "+10");
s("-9.2233720368547758e18", "-0");
s("-9.2233720368547758e18", "0x1A");
s("-9.2233720368547758e18", "1e400");
s("-9.2233720368547758e18", "1e500");
s("-9.2233720368547758e18", "-1e400");
s("-9.2233720368547758e18", "9223372036854775807");
s("-9.2233720368547758e18", "9223372036854775808");
s("-9.2233720368547758e18", "9223372036854775809");
s("-9.2233720368547758e18", "9.2233720368547758e18");
s("-9.2233720368547758e18", "9223372036854775808.0");
s("-9.2233720368547758e18", "-9223372036854775808");
s("-9.2233720368547758e18", "-9223372036854775809");
s("-9.2233720368547758e18", "-9.2233720368547758e18");
s("-9.2233720368547758e18", "18446744073709551616");
s("-9.2233720368547758e18", "10abc");
s("-9.2233720368547758e18", " ");
s("-9.2233720368547758e18", ".5");
s("-9.2233720368547758e18", "5.");
s("-9.2233720368547758e18", "1E1");
s("-9.2233720368547758e18", "0.1");
s("-9.2233720368547758e18", "1e-1");
s("-9.2233720368547758e18", "NAN");
s("-9.2233720368547758e18", "INF");
s("-9.2233720368547758e18", "007");
s("-9.2233720368547758e18", "7");
s("-9.2233720368547758e18", "+0");
s("-9.2233720368547758e18", "-0.0");
s("-9.2233720368547758e18", "0e0");
s("-9.2233720368547758e18", "1e0");
s("18446744073709551616", "");
s("18446744073709551616", "0");
s("18446744073709551616", "00");
s("18446744073709551616", "0.0");
s("18446744073709551616", "abc");
s("18446744073709551616", "10");
s("18446744073709551616", "1e1");
s("18446744073709551616", "10.0");
s("18446744073709551616", " 10");
s("18446744073709551616", "10 ");
s("18446744073709551616", "+10");
s("18446744073709551616", "-0");
s("18446744073709551616", "0x1A");
s("18446744073709551616", "1e400");
s("18446744073709551616", "1e500");
s("18446744073709551616", "-1e400");
s("18446744073709551616", "9223372036854775807");
s("18446744073709551616", "9223372036854775808");
s("18446744073709551616", "9223372036854775809");
s("18446744073709551616", "9.2233720368547758e18");
s("18446744073709551616", "9223372036854775808.0");
s("18446744073709551616", "-9223372036854775808");
s("18446744073709551616", "-9223372036854775809");
s("18446744073709551616", "-9.2233720368547758e18");
s("18446744073709551616", "18446744073709551616");
s("18446744073709551616", "10abc");
s("18446744073709551616", " ");
s("18446744073709551616", ".5");
s("18446744073709551616", "5.");
s("18446744073709551616", "1E1");
s("18446744073709551616", "0.1");
s("18446744073709551616", "1e-1");
s("18446744073709551616", "NAN");
s("18446744073709551616", "INF");
s("18446744073709551616", "007");
s("18446744073709551616", "7");
s("18446744073709551616", "+0");
s("18446744073709551616", "-0.0");
s("18446744073709551616", "0e0");
s("18446744073709551616", "1e0");
s("10abc", "");
s("10abc", "0");
s("10abc", "00");
s("10abc", "0.0");
s("10abc", "abc");
s("10abc", "10");
s("10abc", "1e1");
s("10abc", "10.0");
s("10abc", " 10");
s("10abc", "10 ");
s("10abc", "+10");
s("10abc", "-0");
s("10abc", "0x1A");
s("10abc", "1e400");
s("10abc", "1e500");
s("10abc", "-1e400");
s("10abc", "9223372036854775807");
s("10abc", "9223372036854775808");
s("10abc", "9223372036854775809");
s("10abc", "9.2233720368547758e18");
s("10abc", "9223372036854775808.0");
s("10abc", "-9223372036854775808");
s("10abc", "-9223372036854775809");
s("10abc", "-9.2233720368547758e18");
s("10abc", "18446744073709551616");
s("10abc", "10abc");
s("10abc", " ");
s("10abc", ".5");
s("10abc", "5.");
s("10abc", "1E1");
s("10abc", "0.1");
s("10abc", "1e-1");
s("10abc", "NAN");
s("10abc", "INF");
s("10abc", "007");
s("10abc", "7");
s("10abc", "+0");
s("10abc", "-0.0");
s("10abc", "0e0");
s("10abc", "1e0");
s(" ", "");
s(" ", "0");
s(" ", "00");
s(" ", "0.0");
s(" ", "abc");
s(" ", "10");
s(" ", "1e1");
s(" ", "10.0");
s(" ", " 10");
s(" ", "10 ");
s(" ", "+10");
s(" ", "-0");
s(" ", "0x1A");
s(" ", "1e400");
s(" ", "1e500");
s(" ", "-1e400");
s(" ", "9223372036854775807");
s(" ", "9223372036854775808");
s(" ", "9223372036854775809");
s(" ", "9.2233720368547758e18");
s(" ", "9223372036854775808.0");
s(" ", "-9223372036854775808");
s(" ", "-9223372036854775809");
s(" ", "-9.2233720368547758e18");
s(" ", "18446744073709551616");
s(" ", "10abc");
s(" ", " ");
s(" ", ".5");
s(" ", "5.");
s(" ", "1E1");
s(" ", "0.1");
s(" ", "1e-1");
s(" ", "NAN");
s(" ", "INF");
s(" ", "007");
s(" ", "7");
s(" ", "+0");
s(" ", "-0.0");
s(" ", "0e0");
s(" ", "1e0");
s(".5", "");
s(".5", "0");
s(".5", "00");
s(".5", "0.0");
s(".5", "abc");
s(".5", "10");
s(".5", "1e1");
s(".5", "10.0");
s(".5", " 10");
s(".5", "10 ");
s(".5", "+10");
s(".5", "-0");
s(".5", "0x1A");
s(".5", "1e400");
s(".5", "1e500");
s(".5", "-1e400");
s(".5", "9223372036854775807");
s(".5", "9223372036854775808");
s(".5", "9223372036854775809");
s(".5", "9.2233720368547758e18");
s(".5", "9223372036854775808.0");
s(".5", "-9223372036854775808");
s(".5", "-9223372036854775809");
s(".5", "-9.2233720368547758e18");
s(".5", "18446744073709551616");
s(".5", "10abc");
s(".5", " ");
s(".5", ".5");
s(".5", "5.");
s(".5", "1E1");
s(".5", "0.1");
s(".5", "1e-1");
s(".5", "NAN");
s(".5", "INF");
s(".5", "007");
s(".5", "7");
s(".5", "+0");
s(".5", "-0.0");
s(".5", "0e0");
s(".5", "1e0");
s("5.", "");
s("5.", "0");
s("5.", "00");
s("5.", "0.0");
s("5.", "abc");
s("5.", "10");
s("5.", "1e1");
s("5.", "10.0");
s("5.", " 10");
s("5.", "10 ");
s("5.", "+10");
s("5.", "-0");
s("5.", "0x1A");
s("5.", "1e400");
s("5.", "1e500");
s("5.", "-1e400");
s("5.", "9223372036854775807");
s("5.", "9223372036854775808");
s("5.", "9223372036854775809");
s("5.", "9.2233720368547758e18");
s("5.", "9223372036854775808.0");
s("5.", "-9223372036854775808");
s("5.", "-9223372036854775809");
s("5.", "-9.2233720368547758e18");
s("5.", "18446744073709551616");
s("5.", "10abc");
s("5.", " ");
s("5.", ".5");
s("5.", "5.");
s("5.", "1E1");
s("5.", "0.1");
s("5.", "1e-1");
s("5.", "NAN");
s("5.", "INF");
s("5.", "007");
s("5.", "7");
s("5.", "+0");
s("5.", "-0.0");
s("5.", "0e0");
s("5.", "1e0");
s("1E1", "");
s("1E1", "0");
s("1E1", "00");
s("1E1", "0.0");
s("1E1", "abc");
s("1E1", "10");
s("1E1", "1e1");
s("1E1", "10.0");
s("1E1", " 10");
s("1E1", "10 ");
s("1E1", "+10");
s("1E1", "-0");
s("1E1", "0x1A");
s("1E1", "1e400");
s("1E1", "1e500");
s("1E1", "-1e400");
s("1E1", "9223372036854775807");
s("1E1", "9223372036854775808");
s("1E1", "9223372036854775809");
s("1E1", "9.2233720368547758e18");
s("1E1", "9223372036854775808.0");
s("1E1", "-9223372036854775808");
s("1E1", "-9223372036854775809");
s("1E1", "-9.2233720368547758e18");
s("1E1", "18446744073709551616");
s("1E1", "10abc");
s("1E1", " ");
s("1E1", ".5");
s("1E1", "5.");
s("1E1", "1E1");
s("1E1", "0.1");
s("1E1", "1e-1");
s("1E1", "NAN");
s("1E1", "INF");
s("1E1", "007");
s("1E1", "7");
s("1E1", "+0");
s("1E1", "-0.0");
s("1E1", "0e0");
s("1E1", "1e0");
s("0.1", "");
s("0.1", "0");
s("0.1", "00");
s("0.1", "0.0");
s("0.1", "abc");
s("0.1", "10");
s("0.1", "1e1");
s("0.1", "10.0");
s("0.1", " 10");
s("0.1", "10 ");
s("0.1", "+10");
s("0.1", "-0");
s("0.1", "0x1A");
s("0.1", "1e400");
s("0.1", "1e500");
s("0.1", "-1e400");
s("0.1", "9223372036854775807");
s("0.1", "9223372036854775808");
s("0.1", "9223372036854775809");
s("0.1", "9.2233720368547758e18");
s("0.1", "9223372036854775808.0");
s("0.1", "-9223372036854775808");
s("0.1", "-9223372036854775809");
s("0.1", "-9.2233720368547758e18");
s("0.1", "18446744073709551616");
s("0.1", "10abc");
s("0.1", " ");
s("0.1", ".5");
s("0.1", "5.");
s("0.1", "1E1");
s("0.1", "0.1");
s("0.1", "1e-1");
s("0.1", "NAN");
s("0.1", "INF");
s("0.1", "007");
s("0.1", "7");
s("0.1", "+0");
s("0.1", "-0.0");
s("0.1", "0e0");
s("0.1", "1e0");
s("1e-1", "");
s("1e-1", "0");
s("1e-1", "00");
s("1e-1", "0.0");
s("1e-1", "abc");
s("1e-1", "10");
s("1e-1", "1e1");
s("1e-1", "10.0");
s("1e-1", " 10");
s("1e-1", "10 ");
s("1e-1", "+10");
s("1e-1", "-0");
s("1e-1", "0x1A");
s("1e-1", "1e400");
s("1e-1", "1e500");
s("1e-1", "-1e400");
s("1e-1", "9223372036854775807");
s("1e-1", "9223372036854775808");
s("1e-1", "9223372036854775809");
s("1e-1", "9.2233720368547758e18");
s("1e-1", "9223372036854775808.0");
s("1e-1", "-9223372036854775808");
s("1e-1", "-9223372036854775809");
s("1e-1", "-9.2233720368547758e18");
s("1e-1", "18446744073709551616");
s("1e-1", "10abc");
s("1e-1", " ");
s("1e-1", ".5");
s("1e-1", "5.");
s("1e-1", "1E1");
s("1e-1", "0.1");
s("1e-1", "1e-1");
s("1e-1", "NAN");
s("1e-1", "INF");
s("1e-1", "007");
s("1e-1", "7");
s("1e-1", "+0");
s("1e-1", "-0.0");
s("1e-1", "0e0");
s("1e-1", "1e0");
s("NAN", "");
s("NAN", "0");
s("NAN", "00");
s("NAN", "0.0");
s("NAN", "abc");
s("NAN", "10");
s("NAN", "1e1");
s("NAN", "10.0");
s("NAN", " 10");
s("NAN", "10 ");
s("NAN", "+10");
s("NAN", "-0");
s("NAN", "0x1A");
s("NAN", "1e400");
s("NAN", "1e500");
s("NAN", "-1e400");
s("NAN", "9223372036854775807");
s("NAN", "9223372036854775808");
s("NAN", "9223372036854775809");
s("NAN", "9.2233720368547758e18");
s("NAN", "9223372036854775808.0");
s("NAN", "-9223372036854775808");
s("NAN", "-9223372036854775809");
s("NAN", "-9.2233720368547758e18");
s("NAN", "18446744073709551616");
s("NAN", "10abc");
s("NAN", " ");
s("NAN", ".5");
s("NAN", "5.");
s("NAN", "1E1");
s("NAN", "0.1");
s("NAN", "1e-1");
s("NAN", "NAN");
s("NAN", "INF");
s("NAN", "007");
s("NAN", "7");
s("NAN", "+0");
s("NAN", "-0.0");
s("NAN", "0e0");
s("NAN", "1e0");
s("INF", "");
s("INF", "0");
s("INF", "00");
s("INF", "0.0");
s("INF", "abc");
s("INF", "10");
s("INF", "1e1");
s("INF", "10.0");
s("INF", " 10");
s("INF", "10 ");
s("INF", "+10");
s("INF", "-0");
s("INF", "0x1A");
s("INF", "1e400");
s("INF", "1e500");
s("INF", "-1e400");
s("INF", "9223372036854775807");
s("INF", "9223372036854775808");
s("INF", "9223372036854775809");
s("INF", "9.2233720368547758e18");
s("INF", "9223372036854775808.0");
s("INF", "-9223372036854775808");
s("INF", "-9223372036854775809");
s("INF", "-9.2233720368547758e18");
s("INF", "18446744073709551616");
s("INF", "10abc");
s("INF", " ");
s("INF", ".5");
s("INF", "5.");
s("INF", "1E1");
s("INF", "0.1");
s("INF", "1e-1");
s("INF", "NAN");
s("INF", "INF");
s("INF", "007");
s("INF", "7");
s("INF", "+0");
s("INF", "-0.0");
s("INF", "0e0");
s("INF", "1e0");
s("007", "");
s("007", "0");
s("007", "00");
s("007", "0.0");
s("007", "abc");
s("007", "10");
s("007", "1e1");
s("007", "10.0");
s("007", " 10");
s("007", "10 ");
s("007", "+10");
s("007", "-0");
s("007", "0x1A");
s("007", "1e400");
s("007", "1e500");
s("007", "-1e400");
s("007", "9223372036854775807");
s("007", "9223372036854775808");
s("007", "9223372036854775809");
s("007", "9.2233720368547758e18");
s("007", "9223372036854775808.0");
s("007", "-9223372036854775808");
s("007", "-9223372036854775809");
s("007", "-9.2233720368547758e18");
s("007", "18446744073709551616");
s("007", "10abc");
s("007", " ");
s("007", ".5");
s("007", "5.");
s("007", "1E1");
s("007", "0.1");
s("007", "1e-1");
s("007", "NAN");
s("007", "INF");
s("007", "007");
s("007", "7");
s("007", "+0");
s("007", "-0.0");
s("007", "0e0");
s("007", "1e0");
s("7", "");
s("7", "0");
s("7", "00");
s("7", "0.0");
s("7", "abc");
s("7", "10");
s("7", "1e1");
s("7", "10.0");
s("7", " 10");
s("7", "10 ");
s("7", "+10");
s("7", "-0");
s("7", "0x1A");
s("7", "1e400");
s("7", "1e500");
s("7", "-1e400");
s("7", "9223372036854775807");
s("7", "9223372036854775808");
s("7", "9223372036854775809");
s("7", "9.2233720368547758e18");
s("7", "9223372036854775808.0");
s("7", "-9223372036854775808");
s("7", "-9223372036854775809");
s("7", "-9.2233720368547758e18");
s("7", "18446744073709551616");
s("7", "10abc");
s("7", " ");
s("7", ".5");
s("7", "5.");
s("7", "1E1");
s("7", "0.1");
s("7", "1e-1");
s("7", "NAN");
s("7", "INF");
s("7", "007");
s("7", "7");
s("7", "+0");
s("7", "-0.0");
s("7", "0e0");
s("7", "1e0");
s("+0", "");
s("+0", "0");
s("+0", "00");
s("+0", "0.0");
s("+0", "abc");
s("+0", "10");
s("+0", "1e1");
s("+0", "10.0");
s("+0", " 10");
s("+0", "10 ");
s("+0", "+10");
s("+0", "-0");
s("+0", "0x1A");
s("+0", "1e400");
s("+0", "1e500");
s("+0", "-1e400");
s("+0", "9223372036854775807");
s("+0", "9223372036854775808");
s("+0", "9223372036854775809");
s("+0", "9.2233720368547758e18");
s("+0", "9223372036854775808.0");
s("+0", "-9223372036854775808");
s("+0", "-9223372036854775809");
s("+0", "-9.2233720368547758e18");
s("+0", "18446744073709551616");
s("+0", "10abc");
s("+0", " ");
s("+0", ".5");
s("+0", "5.");
s("+0", "1E1");
s("+0", "0.1");
s("+0", "1e-1");
s("+0", "NAN");
s("+0", "INF");
s("+0", "007");
s("+0", "7");
s("+0", "+0");
s("+0", "-0.0");
s("+0", "0e0");
s("+0", "1e0");
s("-0.0", "");
s("-0.0", "0");
s("-0.0", "00");
s("-0.0", "0.0");
s("-0.0", "abc");
s("-0.0", "10");
s("-0.0", "1e1");
s("-0.0", "10.0");
s("-0.0", " 10");
s("-0.0", "10 ");
s("-0.0", "+10");
s("-0.0", "-0");
s("-0.0", "0x1A");
s("-0.0", "1e400");
s("-0.0", "1e500");
s("-0.0", "-1e400");
s("-0.0", "9223372036854775807");
s("-0.0", "9223372036854775808");
s("-0.0", "9223372036854775809");
s("-0.0", "9.2233720368547758e18");
s("-0.0", "9223372036854775808.0");
s("-0.0", "-9223372036854775808");
s("-0.0", "-9223372036854775809");
s("-0.0", "-9.2233720368547758e18");
s("-0.0", "18446744073709551616");
s("-0.0", "10abc");
s("-0.0", " ");
s("-0.0", ".5");
s("-0.0", "5.");
s("-0.0", "1E1");
s("-0.0", "0.1");
s("-0.0", "1e-1");
s("-0.0", "NAN");
s("-0.0", "INF");
s("-0.0", "007");
s("-0.0", "7");
s("-0.0", "+0");
s("-0.0", "-0.0");
s("-0.0", "0e0");
s("-0.0", "1e0");
s("0e0", "");
s("0e0", "0");
s("0e0", "00");
s("0e0", "0.0");
s("0e0", "abc");
s("0e0", "10");
s("0e0", "1e1");
s("0e0", "10.0");
s("0e0", " 10");
s("0e0", "10 ");
s("0e0", "+10");
s("0e0", "-0");
s("0e0", "0x1A");
s("0e0", "1e400");
s("0e0", "1e500");
s("0e0", "-1e400");
s("0e0", "9223372036854775807");
s("0e0", "9223372036854775808");
s("0e0", "9223372036854775809");
s("0e0", "9.2233720368547758e18");
s("0e0", "9223372036854775808.0");
s("0e0", "-9223372036854775808");
s("0e0", "-9223372036854775809");
s("0e0", "-9.2233720368547758e18");
s("0e0", "18446744073709551616");
s("0e0", "10abc");
s("0e0", " ");
s("0e0", ".5");
s("0e0", "5.");
s("0e0", "1E1");
s("0e0", "0.1");
s("0e0", "1e-1");
s("0e0", "NAN");
s("0e0", "INF");
s("0e0", "007");
s("0e0", "7");
s("0e0", "+0");
s("0e0", "-0.0");
s("0e0", "0e0");
s("0e0", "1e0");
s("1e0", "");
s("1e0", "0");
s("1e0", "00");
s("1e0", "0.0");
s("1e0", "abc");
s("1e0", "10");
s("1e0", "1e1");
s("1e0", "10.0");
s("1e0", " 10");
s("1e0", "10 ");
s("1e0", "+10");
s("1e0", "-0");
s("1e0", "0x1A");
s("1e0", "1e400");
s("1e0", "1e500");
s("1e0", "-1e400");
s("1e0", "9223372036854775807");
s("1e0", "9223372036854775808");
s("1e0", "9223372036854775809");
s("1e0", "9.2233720368547758e18");
s("1e0", "9223372036854775808.0");
s("1e0", "-9223372036854775808");
s("1e0", "-9223372036854775809");
s("1e0", "-9.2233720368547758e18");
s("1e0", "18446744073709551616");
s("1e0", "10abc");
s("1e0", " ");
s("1e0", ".5");
s("1e0", "5.");
s("1e0", "1E1");
s("1e0", "0.1");
s("1e0", "1e-1");
s("1e0", "NAN");
s("1e0", "INF");
s("1e0", "007");
s("1e0", "7");
s("1e0", "+0");
s("1e0", "-0.0");
s("1e0", "0e0");
s("1e0", "1e0");
echo "\n";function i(int $a, int $b): void { echo ($a == $b) ? "1" : "0"; echo ($a != $b) ? "1" : "0"; }
i(1,1); i(1,2); i(0,-0); i(PHP_INT_MAX,PHP_INT_MAX); i(PHP_INT_MIN,PHP_INT_MAX);
echo "|";
f(1.5,1.5); f(1.5,2.5); f(0.0,-0.0); f(NAN,NAN); f(INF,INF); f(INF,-INF); f(NAN,1.0);
echo "|";
b(true,true); b(true,false); b(false,false);
echo "|";
m(1,1.0); m(1,1.5); m(PHP_INT_MAX,9.2233720368547758e18); m(0,-0.0); m(1,NAN); m(2,INF);
echo "|";
n(1.0,1); n(1.5,1); n(-0.0,0); n(NAN,0); n(9.2233720368547758e18,PHP_INT_MAX);
echo "\n";
"##;
const MAIN_PHP: &str = r##"<?php
namespace App;

use function App\Lib\helper;

echo function_exists("\\App\\Lib\\helper") ? "before:y\n" : "before:n\n";
require_once __DIR__ . "/lib.php";
require_once __DIR__ . "/lib.php";
echo function_exists("\\App\\Lib\\helper") ? "after:y\n" : "after:n\n";
echo function_exists("helper") ? "bare:y\n" : "bare:n\n";
echo helper(), "\n";
"##;
const MERGE_EXPECTED: &str = r##"5:1,2,3,4,5|2:1,2|3:3,4,5|0:|3:xx,y,z|3:1.5,2.5,3.5|5:1,x,2.5,1,|4:1,2,1,2|
232132
xx,y;1,x,2.5
"##;
const MERGE_SOURCE: &str = r##"<?php
$a = [1,2]; $b = [3,4,5]; $e = [];
$s1 = ["xx","y"]; $s2 = ["z"];
$f1 = [1.5, 2.5]; $f2 = [3.5];
$m1 = [1, "x", 2.5]; $m2 = [true, null];
$r1 = array_merge($a, $b);   echo count($r1), ":", implode(",", $r1), "|";
$r2 = array_merge($a, $e);   echo count($r2), ":", implode(",", $r2), "|";
$r3 = array_merge($e, $b);   echo count($r3), ":", implode(",", $r3), "|";
$r4 = array_merge($e, $e);   echo count($r4), ":", implode(",", $r4), "|";
$r5 = array_merge($s1, $s2); echo count($r5), ":", implode(",", $r5), "|";
$r6 = array_merge($f1, $f2); echo count($r6), ":", implode(",", $r6), "|";
$r7 = array_merge($m1, $m2); echo count($r7), ":", implode(",", $r7), "|";
$r8 = array_merge($a, $a);   echo count($r8), ":", implode(",", $r8), "|";
echo "\n";
echo count($a), count($b), count($s1), count($s2), count($m1), count($m2), "\n";
echo implode(",", $s1), ";", implode(",", $m1), "\n";
"##;
const MIXED_CLONE_PHP: &str = r##"<?php
function relabel(mixed $x): string
{
    $x = "changed";
    return $x;
}

function describe(mixed $v): string
{
    return is_array($v) ? "array:" . count($v) : "scalar:" . $v;
}

$o = $argc > 5 ? 0 : "orig";
echo relabel($o), " ", $o, "\n";

$list = $argc > 5 ? "none" : [1, 2, 3];
$copy = $list;
echo describe($copy), " ", describe($list), "\n";

$s = $argc > 5 ? 1 : "str";
$t = $s;
$t = $t . "!";
echo $s, " ", $t, "\n";

$total = 0;
for ($i = 0; $i < 50; $i++) {
    $cell = $argc > 5 ? $i : "v" . $i;
    $total += strlen(relabel($cell));
}
echo $total, "\n";
"##;
const MIXED_CLOSURE_EXPECTED: &str = "42,3;[7][s][2.5];3;15\n";
const MIXED_CLOSURE_SOURCE: &str = r##"<?php
$double = function (mixed $x): mixed { return $x * 2; };
$label  = function (mixed $x): string { return "[" . $x . "]"; };
$pick   = function (mixed $a, mixed $b): mixed { return $a; };
echo $double(21), ",", $double(1.5), ";";
echo $label(7), $label("s"), $label(2.5), ";";
echo $pick(3, 9), ";";
$n = 10;
$add = function (mixed $x) use ($n): mixed { return $x + $n; };
echo $add(5), "\n";
"##;
const NULLSAFE_CHAIN_PHP: &str = r##"<?php

class Box {
    public ?Leaf $leaf = null;
}

class Leaf {
    public function run(string $s): string {
        return $s;
    }
}

function noisy(): string {
    echo "N";
    return "ok";
}

$none = null;
$box = new Box();

// The chain stops at the null receiver, so `noisy()` is never called.
echo $none?->leaf?->run(noisy()) ?? "x";
echo "\n";

$box->leaf = new Leaf();
echo $box?->leaf?->run(noisy()) ?? "x";
echo "\n";
"##;
const OUTPUT_BUFFERING_PHP: &str = r##"<?php
ob_start();
echo "hello";
echo strtoupper(ob_get_clean()), "\n";

ob_start();
echo "outer:";
ob_start();
echo "inner";
ob_end_flush();
echo ob_get_clean(), "\n";

ob_start();
echo "1234567";
$status = ob_get_status();
echo ob_get_clean(), "\n";
echo "handler=", $status["name"], " used=", $status["buffer_used"], "\n";

ob_start();
var_dump(["noisy" => "debug"]);
ob_end_clean();
echo "discarded\n";

ob_start(function (string $buffer, int $phase): string {
    return strtoupper($buffer);
});
echo "handled";
ob_end_flush();
echo "\n";

ob_start(function (string $b, int $p): string { return "{" . $b . "}"; }, 8);
echo "12345678";
echo "tail";
ob_end_flush();
echo "\n";
"##;
const PARSE_URL_CORPUS: &str = r#"<?php
// Renders parse_url over the shared fixture corpus in a form that keeps MISSING and
// PRESENT-BUT-EMPTY apart, which is the whole difficulty of this builtin.
function show(string $u): void {
    $r = parse_url($u);
    if (!is_array($r)) { echo "FALSE\n"; return; }
    $keys = ["scheme", "host", "port", "user", "pass", "path", "query", "fragment"];
    foreach ($keys as $k) {
        if (isset($r[$k])) { echo $k, "=<", $r[$k], "> "; }
    }
    echo "\n";
}
show('https://user:pass@example.com:8080/path/to?query=1&x=2#frag');
show('http://example.com');
show('http://example.com:80');
show('http://host: 80');
show('http://host:	80');
show('http://host:
80');
show('http://host:80');
show('http://host:80');
show('http://host:
80');
show('http://host: +80');
show('http://host:   80');
show('http://host:    80');
show('http://');
show('//example.com/path');
show('/just/path?q=1#f');
show('?query=1');
show('#frag');
show('');
show('http://example.com:-1');
show('http://example.com:99999');
show('http://example.com:0');
show('http://[::1]:8080/path');
show('http://:pass@host');
show('http://example.com#');
show('http://example.com/path?q');
show('////example.com');
show('http:///example.com');
show('mailto:user@example.com');
show('example.com:80/path');
show('scheme:');
show('user@host/path');
show('http://user@host');
show('http://host?');
show('http://host/path#frag?still-frag');
show('http://host/path');
"#;
const PHP_EXPECTED: &str = r##"5:10,20,30,40,50|5:10,20,30,40,50|1:50|5:10,20,30,40,50|4:20,30,40,50|1:50|0:|0:|0:|4:10,20,30,40|0:|1:10|3:10,20,30|5:10,20,30,40,50|0:|0:|0:|1:50|1:50|1:50|0:|4:10,20,30,40|0:|1:10|3:10,20,30|5:10,20,30,40,50|0:|2:30,40|0:|1:30|3:30,40,50|3:30,40,50|5:10,20,30,40,50|0:|0:|5:10,20,30,40,50|5:10,20,30,40,50|
"##;
const PHP_SOURCE: &str = r##"<?php
$s = [10,20,30,40,50];
$v0 = array_slice($s, -9); echo count($v0), ":", implode(",", $v0), "|";
$v1 = array_slice($s, -5); echo count($v1), ":", implode(",", $v1), "|";
$v2 = array_slice($s, -1); echo count($v2), ":", implode(",", $v2), "|";
$v3 = array_slice($s, 0); echo count($v3), ":", implode(",", $v3), "|";
$v4 = array_slice($s, 1); echo count($v4), ":", implode(",", $v4), "|";
$v5 = array_slice($s, 4); echo count($v5), ":", implode(",", $v5), "|";
$v6 = array_slice($s, 5); echo count($v6), ":", implode(",", $v6), "|";
$v7 = array_slice($s, 9); echo count($v7), ":", implode(",", $v7), "|";
$v8 = array_slice($s, -6, -6); echo count($v8), ":", implode(",", $v8), "|";
$v9 = array_slice($s, -6, -1); echo count($v9), ":", implode(",", $v9), "|";
$v10 = array_slice($s, -6, 0); echo count($v10), ":", implode(",", $v10), "|";
$v11 = array_slice($s, -6, 1); echo count($v11), ":", implode(",", $v11), "|";
$v12 = array_slice($s, -6, 3); echo count($v12), ":", implode(",", $v12), "|";
$v13 = array_slice($s, -6, 7); echo count($v13), ":", implode(",", $v13), "|";
$v14 = array_slice($s, -1, -6); echo count($v14), ":", implode(",", $v14), "|";
$v15 = array_slice($s, -1, -1); echo count($v15), ":", implode(",", $v15), "|";
$v16 = array_slice($s, -1, 0); echo count($v16), ":", implode(",", $v16), "|";
$v17 = array_slice($s, -1, 1); echo count($v17), ":", implode(",", $v17), "|";
$v18 = array_slice($s, -1, 3); echo count($v18), ":", implode(",", $v18), "|";
$v19 = array_slice($s, -1, 7); echo count($v19), ":", implode(",", $v19), "|";
$v20 = array_slice($s, 0, -6); echo count($v20), ":", implode(",", $v20), "|";
$v21 = array_slice($s, 0, -1); echo count($v21), ":", implode(",", $v21), "|";
$v22 = array_slice($s, 0, 0); echo count($v22), ":", implode(",", $v22), "|";
$v23 = array_slice($s, 0, 1); echo count($v23), ":", implode(",", $v23), "|";
$v24 = array_slice($s, 0, 3); echo count($v24), ":", implode(",", $v24), "|";
$v25 = array_slice($s, 0, 7); echo count($v25), ":", implode(",", $v25), "|";
$v26 = array_slice($s, 2, -6); echo count($v26), ":", implode(",", $v26), "|";
$v27 = array_slice($s, 2, -1); echo count($v27), ":", implode(",", $v27), "|";
$v28 = array_slice($s, 2, 0); echo count($v28), ":", implode(",", $v28), "|";
$v29 = array_slice($s, 2, 1); echo count($v29), ":", implode(",", $v29), "|";
$v30 = array_slice($s, 2, 3); echo count($v30), ":", implode(",", $v30), "|";
$v31 = array_slice($s, 2, 7); echo count($v31), ":", implode(",", $v31), "|";
$v32 = array_slice($s, PHP_INT_MIN); echo count($v32), ":", implode(",", $v32), "|";
$v33 = array_slice($s, PHP_INT_MAX); echo count($v33), ":", implode(",", $v33), "|";
$v34 = array_slice($s, 0, PHP_INT_MIN); echo count($v34), ":", implode(",", $v34), "|";
$v35 = array_slice($s, 0, PHP_INT_MAX); echo count($v35), ":", implode(",", $v35), "|";
$v36 = array_slice($s, PHP_INT_MIN, PHP_INT_MAX); echo count($v36), ":", implode(",", $v36), "|";
echo "\n";
"##;
const PREG_PROBE: &str = r#"<?php
echo 0, "=", preg_match("/^hello preg\$/", "hello preg"), "\n";
echo 1, "=", preg_match("/^hello preg\$/", "hello pregx"), "\n";
echo 2, "=", preg_match("/^hello preg\$/", "say hello preg"), "\n";
echo 3, "=", preg_match("/hello/", "say hello there"), "\n";
echo 4, "=", preg_match("/^\$/", ""), "\n";
echo 5, "=", preg_match("/a/", ""), "\n";
echo 6, "=", preg_match("/a.c/", "abc"), "\n";
echo 7, "=", preg_match("/a.c/", "a\nc"), "\n";
echo 8, "=", preg_match("/a.c/s", "a\nc"), "\n";
echo 9, "=", preg_match("/^b/", "a\nb"), "\n";
echo 10, "=", preg_match("/^b/m", "a\nb"), "\n";
echo 11, "=", preg_match("/c\$/", "c\n"), "\n";
echo 12, "=", preg_match("/c\$/", "c\nd"), "\n";
echo 13, "=", preg_match("/c\$/m", "c\nd"), "\n";
echo 14, "=", preg_match("/\\Ac/", "c"), "\n";
echo 15, "=", preg_match("/c\\z/", "c\n"), "\n";
echo 16, "=", preg_match("/[abc]+/", "xxbxx"), "\n";
echo 17, "=", preg_match("/[^abc]/", "abc"), "\n";
echo 18, "=", preg_match("/[a-c]/", "b"), "\n";
echo 19, "=", preg_match("/[a-c]/", "d"), "\n";
echo 20, "=", preg_match("/^[]]\$/", "]"), "\n";
echo 21, "=", preg_match("/^[a-]\$/", "-"), "\n";
echo 22, "=", preg_match("/\\d+/", "abc123"), "\n";
echo 23, "=", preg_match("/^\\d+\$/", "abc123"), "\n";
echo 24, "=", preg_match("/^\\w+\$/", "a_1"), "\n";
echo 25, "=", preg_match("/^\\s\$/", "\t"), "\n";
echo 26, "=", preg_match("/^\\D\$/", "5"), "\n";
echo 27, "=", preg_match("/^[\\d.]+\$/", "1.5"), "\n";
echo 28, "=", preg_match("/^(?:cat|dog)\$/", "dog"), "\n";
echo 29, "=", preg_match("/^(?:cat|dog)\$/", "cow"), "\n";
echo 30, "=", preg_match("/^(cat|dog)s\$/", "cats"), "\n";
echo 31, "=", preg_match("/^a|b\$/", "a"), "\n";
echo 32, "=", preg_match("/^(?:a|b|c)+\$/", "abcba"), "\n";
echo 33, "=", preg_match("/^a*\$/", ""), "\n";
echo 34, "=", preg_match("/^a*\$/", "aaa"), "\n";
echo 35, "=", preg_match("/^a+\$/", ""), "\n";
echo 36, "=", preg_match("/^ab?c\$/", "ac"), "\n";
echo 37, "=", preg_match("/^ab?c\$/", "abc"), "\n";
echo 38, "=", preg_match("/^a{3}\$/", "aaa"), "\n";
echo 39, "=", preg_match("/^a{3}\$/", "aa"), "\n";
echo 40, "=", preg_match("/^a{2,}\$/", "aaaa"), "\n";
echo 41, "=", preg_match("/^a{2,3}\$/", "a"), "\n";
echo 42, "=", preg_match("/^a{2,3}\$/", "aaa"), "\n";
echo 43, "=", preg_match("/^a{2,3}\$/", "aaaa"), "\n";
echo 44, "=", preg_match("/^(?:ab)+\$/", "ababab"), "\n";
echo 45, "=", preg_match("/^.*b/", "aabab"), "\n";
echo 46, "=", preg_match("/^.*?b/", "aabab"), "\n";
echo 47, "=", preg_match("/^a??a\$/", "a"), "\n";
echo 48, "=", preg_match("/^HeLLo\$/i", "hello"), "\n";
echo 49, "=", preg_match("/^HeLLo\$/i", "hellO"), "\n";
echo 50, "=", preg_match("/^[a-z]+\$/i", "ABC"), "\n";
echo 51, "=", preg_match("/^abc\$/", "ABC"), "\n";
echo 52, "=", preg_match("/\\bcat\\b/", "the cat sat"), "\n";
echo 53, "=", preg_match("/\\bcat\\b/", "concatenate"), "\n";
echo 54, "=", preg_match("/\\Bcat\\B/", "concatenate"), "\n";
echo 55, "=", preg_match("/^\\ba/", "a"), "\n";
echo 56, "=", preg_match("/^a\\.c\$/", "a.c"), "\n";
echo 57, "=", preg_match("/^a\\.c\$/", "abc"), "\n";
echo 58, "=", preg_match("/^a\\tb\$/", "a\tb"), "\n";
echo 59, "=", preg_match("/^\\\$5\$/", "\$5"), "\n";
echo 60, "=", preg_match("/^(?:a?)*\$/", "aaa"), "\n";
echo 61, "=", preg_match("/^(?:a?)*\$/", ""), "\n";
echo 62, "=", preg_match("/(?:x?)*b/", "b"), "\n";
echo 63, "=", preg_match("/^(?:a?b?)*\$/", "ba"), "\n";
echo 64, "=", preg_match("/^(?:a?)*x|y\$/", "y"), "\n";
echo 65, "=", preg_match("/^(?:(?:a?)*)*\$/", "aa"), "\n";
echo 66, "=", preg_match("/^a(?:b?)*a\$/", "aa"), "\n";
echo 67, "=", preg_match("/^(?:a(?:b?)*)*\$/", "aa"), "\n";
echo 68, "=", preg_match("/^(?:a*)+\$/", "aaa"), "\n";
echo 69, "=", preg_match("/^(?:a*)+\$/", "b"), "\n";
echo 70, "=", preg_match("/^\\\\\$/", "\\"), "\n";
"#;
const PROBE: &str = r#"<?php
bcscale(2);

echo "s1=", bcscale(4), "\n";
echo "s2=", bcscale(2), "\n";

echo "add 1+2=", bcadd("1", "2"), "\n";
echo "add 149.99+32.99=", bcadd("149.99", "32.99"), "\n";
echo "add 0.005+0.004=", bcadd("0.005", "0.004"), "\n";
echo "add -5+3=", bcadd("-5", "3"), "\n";
echo "add 5+-3=", bcadd("5", "-3"), "\n";
echo "add -5+-3=", bcadd("-5", "-3"), "\n";
echo "add 999.99+0.01=", bcadd("999.99", "0.01"), "\n";
echo "add 1.5+2.25 s4=", bcadd("1.5", "2.25", 4), "\n";
echo "add 0+0=", bcadd("0", "0"), "\n";
echo "add big=", bcadd("123456789012345678901234567890", "1"), "\n";
echo "add +5+1=", bcadd("+5", "1"), "\n";
echo "add .5+1=", bcadd(".5", "1"), "\n";
echo "add 5.+1=", bcadd("5.", "1"), "\n";
echo "add -0.5+0.5=", bcadd("-0.5", "0.5"), "\n";

echo "mul 149.99*0.22=", bcmul("149.99", "0.22"), "\n";
echo "mul 2*3=", bcmul("2", "3"), "\n";
echo "mul -2*3=", bcmul("-2", "3"), "\n";
echo "mul -2*-3=", bcmul("-2", "-3"), "\n";
echo "mul 0.1*0.1=", bcmul("0.1", "0.1"), "\n";
echo "mul 0.1*0.1 s4=", bcmul("0.1", "0.1", 4), "\n";
echo "mul 1.5*0=", bcmul("1.5", "0"), "\n";
echo "mul big=", bcmul("12345678901234567890", "98765432109876543210", 0), "\n";

function dm($r) { return "[" . $r[0] . "," . $r[1] . "]"; }
echo "dm 182.98/10=", dm(bcdivmod("182.98", "10")), "\n";
echo "dm 7/2=", dm(bcdivmod("7", "2")), "\n";
echo "dm -7/2=", dm(bcdivmod("-7", "2")), "\n";
echo "dm 7/-2=", dm(bcdivmod("7", "-2")), "\n";
echo "dm -7/-2=", dm(bcdivmod("-7", "-2")), "\n";
echo "dm 1/3 s4=", dm(bcdivmod("1", "3", 4)), "\n";
echo "dm 100/7=", dm(bcdivmod("100", "7")), "\n";
echo "dm 0/5=", dm(bcdivmod("0", "5")), "\n";

try { dm(bcdivmod("1", "0")); } catch (Throwable $e) { echo "zero=", get_class($e), "\n"; }
try { echo bcadd("nope", "1"), "\n"; } catch (Throwable $e) { echo "bad=", get_class($e), "\n"; }
echo "done\n";
"#;
const PROP_UNSET_CAUGHT_EXPECTED: &str = "caught:Typed property Box::$n must not be accessed before initialization;still here;4;caught2:Typed property Box::$tag must not be accessed before initialization\n";
const PROP_UNSET_CAUGHT_SOURCE: &str = r##"<?php
class Box { public int $n = 1; public ?string $tag = "t"; }
$b = new Box();
unset($b->n);
try {
    echo $b->n, "\n";
} catch (Error $e) {
    echo "caught:", $e->getMessage(), ";";
}
echo "still here;";
$b->n = 4;
echo $b->n, ";";
unset($b->tag);
try {
    echo $b->tag, "\n";
} catch (Error $e) {
    echo "caught2:", $e->getMessage(), "\n";
}
"##;
const PROP_UNSET_EXPECTED: &str = "yyy;yyyy;nnn;nnnn;yyy;yy;9,xy,u,1,5;-1;n;y;n;y,1;e\n";
const PROP_UNSET_SOURCE: &str = r##"<?php
class Leaf { public int $v = 1; }

class Box {
    public int $n = 1;
    public float $f = 1.5;
    public bool $b = true;
    public string $s = "abcdefgh";
    public ?string $tag = "t";
    public ?Leaf $leaf = null;
    public mixed $m = 3;

    public function clear(): void { unset($this->n); }
    public function has(): bool { return isset($this->n); }
}

$o = new Box();
$o->leaf = new Leaf();

// Every shape set, then every shape removed.
echo isset($o->n) ? "y" : "n", isset($o->f) ? "y" : "n", isset($o->b) ? "y" : "n", ";";
echo isset($o->s) ? "y" : "n", isset($o->tag) ? "y" : "n", isset($o->leaf) ? "y" : "n", isset($o->m) ? "y" : "n", ";";
unset($o->n, $o->f, $o->b, $o->s, $o->tag, $o->leaf, $o->m);
echo isset($o->n) ? "y" : "n", isset($o->f) ? "y" : "n", isset($o->b) ? "y" : "n", ";";
echo isset($o->s) ? "y" : "n", isset($o->tag) ? "y" : "n", isset($o->leaf) ? "y" : "n", isset($o->m) ? "y" : "n", ";";
// Writing brings each one back.
$o->n = 9;
$o->s = "xy";
$o->tag = "u";
$o->leaf = new Leaf();
$o->m = 5;
echo isset($o->n) ? "y" : "n", isset($o->s) ? "y" : "n", isset($o->tag) ? "y" : "n", ";";
echo isset($o->leaf) ? "y" : "n", isset($o->m) ? "y" : "n", ";";
echo $o->n, ",", $o->s, ",", $o->tag, ",", $o->leaf->v, ",", $o->m, ";";
// A repeated unset is a no-op, and `??` reads the removed slot as absent.
unset($o->n);
unset($o->n);
echo $o->n ?? -1, ";";
echo isset($o->n) ? "y" : "n", ";";
// unset from inside a method, read back through another method.
$p = new Box();
echo $p->has() ? "y" : "n", ";";
$p->clear();
echo $p->has() ? "y" : "n", ";";
// A second object is untouched by the first one's unset.
$q = new Box();
echo isset($q->n) ? "y" : "n", ",", $q->n, ";";
// empty() over a removed slot.
echo empty($p->n) ? "e" : "f", "\n";
"##;
const RANGE_EXPECTED: &str = r##"5:1,2,3,4,5|5:5,4,3,2,1|1:0|6:-3,-2,-1,0,1,2|6:2,1,0,-1,-2,-3|1:-1|4:100,99,98,97|3:9223372036854775805,9223372036854775806,9223372036854775807|3:-9223372036854775808,-9223372036854775807,-9223372036854775806|4:9223372036854775807,9223372036854775806,9223372036854775805,9223372036854775804|1.2.3.4.|5:1,2,3,4,5|
"##;
const RANGE_SOURCE: &str = r##"<?php
function p(array $r): void { echo count($r), ":", implode(",", $r), "|"; }
p(range(1, 5)); p(range(5, 1)); p(range(0, 0)); p(range(-3, 2)); p(range(2, -3));
p(range(-1, -1)); p(range(100, 97)); p(range(PHP_INT_MAX - 2, PHP_INT_MAX));
p(range(PHP_INT_MIN, PHP_INT_MIN + 2)); p(range(PHP_INT_MAX, PHP_INT_MAX - 3));
foreach (range(1, 4) as $n) { echo $n, "."; }
echo "|"; p(range(1, 5)); echo "\n";
"##;
const ROUND_EXPECTED: &str = r##"0|-0|1|-1|2|-2|3|-3|2|-2|3|
0|-0|4.5035996273705E+15|9.007199254741E+15|
1.0E+15|1.0E+16|-1.0E+16|1.0E+300|-1.0E+300|INF|-INF|NAN|0|
ff|FF|101|10
ffffffffffffffff|FFFFFFFFFFFFFF01|1111111111111111111111111111111111111111111111111111111111111111|1777777777777777777777
[000000ff][ff      ][     101][00000101]
7fffffffffffffff|1000000000000000000000000000000000000000000000000000000000000000
"##;
const ROUND_SOURCE: &str = r##"<?php
foreach ([0.0, -0.0, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 2.4, -2.4, 2.6] as $v) { echo round($v), "|"; }
echo "\n";
foreach ([0.49999999999999994, -0.49999999999999994, 4503599627370495.5, 9007199254740993.0] as $v) { echo round($v), "|"; }
echo "\n";
foreach ([1e15, 1e16, -1e16, 1e300, -1e300, INF, -INF, NAN, 1e-300] as $v) { echo round($v), "|"; }
echo "\n";
echo sprintf("%x|%X|%b|%o", 255, 255, 5, 8), "\n";
echo sprintf("%x|%X|%b|%o", -1, -255, -1, -1), "\n";
echo sprintf("[%08x][%-8x][%8b][%08b]", 255, 255, 5, 5), "\n";
echo sprintf("%x|%b", PHP_INT_MAX, PHP_INT_MIN), "\n";
"##;
const SORT_EXPECTED: &str = r##"1,3,3,5,9;9,5,3,3,1;;;7;7;1,2;2,1;1,2,3;3,2,1;1,2,3;3,2,1;-5,-1,0,5;5,0,-1,-5;0,0,0;0,0,0;-9223372036854775808,0,9223372036854775807;9223372036854775807,0,-9223372036854775808;-2.5,0,1.5,1.5;1.5,1.5,0,-2.5;1,2,3;3,2,1;-0,0;-0,0;-34,19,25;25,19,-34;-42,10,24,27,30;30,27,24,10,-42;;;-26,-21,-17,10,19,20,41;41,20,19,10,-17,-21,-26;-31,-31,-21,0,10,16,31,31;31,31,16,10,0,-21,-31,-31;-49,-42,-30,35,44,49;49,44,35,-30,-42,-49;;;-47,-16,10,49;49,10,-16,-47;0,4,6,23,41,43;43,41,23,6,4,0;-38,-4;-4,-38;;;-23,13;13,-23;5,30,36,49;49,36,30,5;-1,3,14,23;23,14,3,-1;-21,2,18,24,24;24,24,18,2,-21;-47,-15,27,35,37;37,35,27,-15,-47;-9,39;39,-9;-37,-23,22,23,23,31,33,41;41,33,31,23,23,22,-23,-37;-42,-35,-14,11;11,-14,-35,-42;-48,-42,-39,-31,-13,-6,2;2,-6,-13,-31,-39,-42,-48;
apple|fig|pear;pear|fig|apple;9|10|1e1|10.0;10|1e1|10.0|9;ABC|a|abc|zz;9223372036854775807|9223372036854775808|9223372036854775809;1e400|1e401|inf;007|7|7.0; 1|1 |1;only;;"##;
const SORT_SOURCE: &str = r##"<?php
$a0 = [5,3,9,1,3]; sort($a0); echo implode(",", $a0), ";";
$b0 = [5,3,9,1,3]; rsort($b0); echo implode(",", $b0), ";";
$a1 = []; sort($a1); echo implode(",", $a1), ";";
$b1 = []; rsort($b1); echo implode(",", $b1), ";";
$a2 = [7]; sort($a2); echo implode(",", $a2), ";";
$b2 = [7]; rsort($b2); echo implode(",", $b2), ";";
$a3 = [2,1]; sort($a3); echo implode(",", $a3), ";";
$b3 = [2,1]; rsort($b3); echo implode(",", $b3), ";";
$a4 = [1,2,3]; sort($a4); echo implode(",", $a4), ";";
$b4 = [1,2,3]; rsort($b4); echo implode(",", $b4), ";";
$a5 = [3,2,1]; sort($a5); echo implode(",", $a5), ";";
$b5 = [3,2,1]; rsort($b5); echo implode(",", $b5), ";";
$a6 = [-5,0,5,-1]; sort($a6); echo implode(",", $a6), ";";
$b6 = [-5,0,5,-1]; rsort($b6); echo implode(",", $b6), ";";
$a7 = [0,0,0]; sort($a7); echo implode(",", $a7), ";";
$b7 = [0,0,0]; rsort($b7); echo implode(",", $b7), ";";
$a8 = [PHP_INT_MAX, PHP_INT_MIN, 0]; sort($a8); echo implode(",", $a8), ";";
$b8 = [PHP_INT_MAX, PHP_INT_MIN, 0]; rsort($b8); echo implode(",", $b8), ";";
$a9 = [1.5,-2.5,0.0,1.5]; sort($a9); echo implode(",", $a9), ";";
$b9 = [1.5,-2.5,0.0,1.5]; rsort($b9); echo implode(",", $b9), ";";
$a10 = [3.0,1.0,2.0]; sort($a10); echo implode(",", $a10), ";";
$b10 = [3.0,1.0,2.0]; rsort($b10); echo implode(",", $b10), ";";
$a11 = [-0.0,0.0]; sort($a11); echo implode(",", $a11), ";";
$b11 = [-0.0,0.0]; rsort($b11); echo implode(",", $b11), ";";
$a12 = [25,19,-34]; sort($a12); echo implode(",", $a12), ";";
$b12 = [25,19,-34]; rsort($b12); echo implode(",", $b12), ";";
$a13 = [27,10,30,24,-42]; sort($a13); echo implode(",", $a13), ";";
$b13 = [27,10,30,24,-42]; rsort($b13); echo implode(",", $b13), ";";
$a14 = []; sort($a14); echo implode(",", $a14), ";";
$b14 = []; rsort($b14); echo implode(",", $b14), ";";
$a15 = [-17,20,-21,-26,41,10,19]; sort($a15); echo implode(",", $a15), ";";
$b15 = [-17,20,-21,-26,41,10,19]; rsort($b15); echo implode(",", $b15), ";";
$a16 = [10,0,31,-31,-21,31,-31,16]; sort($a16); echo implode(",", $a16), ";";
$b16 = [10,0,31,-31,-21,31,-31,16]; rsort($b16); echo implode(",", $b16), ";";
$a17 = [44,-49,35,49,-42,-30]; sort($a17); echo implode(",", $a17), ";";
$b17 = [44,-49,35,49,-42,-30]; rsort($b17); echo implode(",", $b17), ";";
$a18 = []; sort($a18); echo implode(",", $a18), ";";
$b18 = []; rsort($b18); echo implode(",", $b18), ";";
$a19 = [49,-47,-16,10]; sort($a19); echo implode(",", $a19), ";";
$b19 = [49,-47,-16,10]; rsort($b19); echo implode(",", $b19), ";";
$a20 = [41,4,0,43,23,6]; sort($a20); echo implode(",", $a20), ";";
$b20 = [41,4,0,43,23,6]; rsort($b20); echo implode(",", $b20), ";";
$a21 = [-4,-38]; sort($a21); echo implode(",", $a21), ";";
$b21 = [-4,-38]; rsort($b21); echo implode(",", $b21), ";";
$a22 = []; sort($a22); echo implode(",", $a22), ";";
$b22 = []; rsort($b22); echo implode(",", $b22), ";";
$a23 = [13,-23]; sort($a23); echo implode(",", $a23), ";";
$b23 = [13,-23]; rsort($b23); echo implode(",", $b23), ";";
$a24 = [36,5,49,30]; sort($a24); echo implode(",", $a24), ";";
$b24 = [36,5,49,30]; rsort($b24); echo implode(",", $b24), ";";
$a25 = [3,14,-1,23]; sort($a25); echo implode(",", $a25), ";";
$b25 = [3,14,-1,23]; rsort($b25); echo implode(",", $b25), ";";
$a26 = [18,24,2,24,-21]; sort($a26); echo implode(",", $a26), ";";
$b26 = [18,24,2,24,-21]; rsort($b26); echo implode(",", $b26), ";";
$a27 = [37,-47,-15,27,35]; sort($a27); echo implode(",", $a27), ";";
$b27 = [37,-47,-15,27,35]; rsort($b27); echo implode(",", $b27), ";";
$a28 = [39,-9]; sort($a28); echo implode(",", $a28), ";";
$b28 = [39,-9]; rsort($b28); echo implode(",", $b28), ";";
$a29 = [23,22,-37,41,33,-23,31,23]; sort($a29); echo implode(",", $a29), ";";
$b29 = [23,22,-37,41,33,-23,31,23]; rsort($b29); echo implode(",", $b29), ";";
$a30 = [-14,-35,-42,11]; sort($a30); echo implode(",", $a30), ";";
$b30 = [-14,-35,-42,11]; rsort($b30); echo implode(",", $b30), ";";
$a31 = [-39,-6,-42,2,-31,-48,-13]; sort($a31); echo implode(",", $a31), ";";
$b31 = [-39,-6,-42,2,-31,-48,-13]; rsort($b31); echo implode(",", $b31), ";";
echo "
";$s0 = ["pear","apple","fig"]; sort($s0); echo implode("|", $s0), ";";
$t0 = ["pear","apple","fig"]; rsort($t0); echo implode("|", $t0), ";";
$s1 = ["10","9","1e1","10.0"]; sort($s1); echo implode("|", $s1), ";";
$t1 = ["10","9","1e1","10.0"]; rsort($t1); echo implode("|", $t1), ";";
$s2 = ["abc","ABC","zz","a"]; sort($s2); echo implode("|", $s2), ";";
$s3 = ["9223372036854775808","9223372036854775807","9223372036854775809"]; sort($s3); echo implode("|", $s3), ";";
$s4 = ["1e400","1e401","inf"]; sort($s4); echo implode("|", $s4), ";";
$s5 = ["007","7","7.0"]; sort($s5); echo implode("|", $s5), ";";
$s6 = [" 1","1 ","1"]; sort($s6); echo implode("|", $s6), ";";
$s7 = ["only"]; sort($s7); echo implode("|", $s7), ";";
$s8 = []; sort($s8); echo implode("|", $s8), ";";
"##;
const SPACESHIP_EXPECTED: &str =
    "1,-1,0;1,0,-1;1,-1,0,1;1,1,1;1,-1,0,0;0,-1,1;1,-1,0,0;-1,1,0,1;1,2,3,4,5;5,4,3,2,1\n";
const SPACESHIP_SOURCE: &str = r##"<?php
// Two longs compare AS LONGS: converting to double first would lose the last bit and answer 0.
$big = PHP_INT_MAX;
echo $big <=> $big - 1, ",", $big - 1 <=> $big, ",", $big <=> $big, ";";

// Ordinary integers, both directions and the tie.
$n = $argc;
echo $n <=> 0, ",", $n <=> 1, ",", $n <=> 2, ";";

// A float on either side makes it a double comparison.
$f = 1.5;
echo $f <=> 1, ",", 1 <=> $f, ",", $f <=> 1.5, ",", 2 <=> $f, ";";

// php answers 1 for a NaN in BOTH directions, where a plain `gt - lt` would answer 0.
$nan = sqrt(-1.0);
echo $nan <=> 1.0, ",", 1.0 <=> $nan, ",", $nan <=> $nan, ";";

// Infinities order normally; zero and negative zero are equal.
$inf = INF;
echo $inf <=> 1.0, ",", -$inf <=> 1.0, ",", $inf <=> $inf, ",", 0.0 <=> -0.0, ";";

// A BOXED operand carries its own tag, so the comparison runs on php's table rather than on
// a cast. One side boxed, the other a plain long, in both operand orders.
$m = [1, 2.5, "3", true, null];
echo $m[0] <=> 1, ",", $m[0] <=> 2, ",", 2 <=> $m[0], ";";
echo $m[1] <=> 2, ",", $m[1] <=> 3, ",", $m[3] <=> true, ",", $m[4] <=> null, ";";

// Both sides boxed, across tags.
echo $m[0] <=> $m[1], ",", $m[1] <=> $m[0], ",", $m[0] <=> $m[0], ",", $m[3] <=> $m[4], ";";

// The shape `<=>` exists for: a usort comparator, and its reverse.
$xs = [5, 1, 4, 2, 3];
usort($xs, function (int $a, int $b): int { return $a <=> $b; });
echo implode(",", $xs), ";";
$ys = [5, 1, 4, 2, 3];
usort($ys, function (int $a, int $b): int { return $b <=> $a; });
echo implode(",", $ys), "\n";
"##;
const STATIC_LOCAL_EXPECTED: &str =
    "123;101,201,102,202;start-a|start-a-b;1.5,3.75,TF;1,2,3;zero,two;5;-1,7;1,2,3;1,2,2,4;8,9\n";
const STATIC_LOCAL_SOURCE: &str = r##"<?php
// The initializer runs once; every later call finds what the last one left.
function counter(): int {
    static $n = 0;
    $n = $n + 1;
    return $n;
}
echo counter(), counter(), counter(), ";";

// Two functions, one variable name: two cells. Keying the cell by the NAME alone would make
// these one counter.
function a(): int { static $n = 100; $n = $n + 1; return $n; }
function b(): int { static $n = 200; $n = $n + 1; return $n; }
echo a(), ",", b(), ",", a(), ",", b(), ";";

// A string static owns what it holds across calls, and gives up the block it held.
function tag(string $suffix): string {
    static $acc = "start";
    $acc = $acc . $suffix;
    return $acc;
}
echo tag("-a"), "|", tag("-b"), ";";

// A float, and a bool the initializer must not re-run over: `false` and "untouched" are the
// same bytes, so the flag has to be separate storage.
function avg(float $x): float {
    static $total = 0.0;
    $total = $total + $x;
    return $total;
}
function toggle(): bool {
    static $on = false;
    $on = !$on;
    return $on;
}
echo avg(1.5), ",", avg(2.25), ",", toggle() ? "T" : "F", toggle() ? "T" : "F", ";";

// An ARRAY static that grows. `__rt_array_grow` frees the old block and answers a new pointer,
// so the cell has to take it or the next call reads freed storage.
function collect(int $x): array {
    static $seen = [];
    $seen[] = $x;
    return $seen;
}
collect(1);
collect(2);
echo implode(",", collect(3)), ";";

// An array static that is only READ after its initializer.
function table(int $i): string {
    static $names = ["zero", "one", "two"];
    return $names[$i];
}
echo table(0), ",", table(2), ";";

// Recursion: one cell, entered many times before the first call returns.
function depth(int $n): int {
    static $max = 0;
    if ($n > $max) {
        $max = $n;
    }
    if ($n < 5) {
        depth($n + 1);
    }
    return $max;
}
echo depth(0), ";";

// A static read before anything writes it in that call.
function memo(int $k): int {
    static $last = -1;
    $prev = $last;
    $last = $k;
    return $prev;
}
echo memo(7), ",", memo(8), ";";

// One inside an instance method (shared by every instance), one inside a static method, and
// two methods of one class that must not share a cell.
class Reg {
    public function next(): int { static $k = 0; $k = $k + 1; return $k; }
    public static function a(): int { static $n = 0; $n = $n + 1; return $n; }
    public static function b(): int { static $n = 0; $n = $n + 2; return $n; }
}
$box = new Reg();
$other = new Reg();
echo $box->next(), ",", $other->next(), ",", $box->next(), ";";
echo Reg::a(), ",", Reg::b(), ",", Reg::a(), ",", Reg::b(), ";";

// And one inside a closure.
$make = function (): int { static $c = 7; $c = $c + 1; return $c; };
echo $make(), ",", $make(), "\n";
"##;
const STATIC_PROPERTY_EXPECTED: &str =
    "100,base,1.5,n;106,106;changed,changed;changed!;3;0;3,y;0,2,5;1,2,2;1,2,9,100;9\n";
const STATIC_PROPERTY_SOURCE: &str = r##"<?php
class Base {
    public static int $shared = 100;
    public static string $tag = "base";
    public static float $ratio = 1.5;
    public static bool $on = false;
}
class Child extends Base {}
class Scoped {
    public static int $shared = 100;
    public static array $log = [];
    public static array $seeded = [3, 5];

    // `self::` is a COMPILE-TIME scope: it names the class this method is written in.
    public static function note(int $value): int {
        self::$log[] = $value;
        return count(self::$log);
    }
}
class Late extends Scoped {
    public static int $shared = 7;
    public static array $log = [];

    // `static::` is not: it names the CALLED class, so `Late::bump()` must reach Late's own
    // slots and leave Scoped's alone.
    public static function bump(): int {
        static::$shared = static::$shared + 1;
        static::$log[] = static::$shared;
        return count(static::$log);
    }
}
class Counter {
    public static int $n = 0;
    public static function tick(): int { Counter::$n = Counter::$n + 1; return Counter::$n; }
    public static function reset(): void { Counter::$n = 0; }
}
echo Base::$shared, ",", Base::$tag, ",", Base::$ratio, ",", Base::$on ? "y" : "n", ";";
Base::$shared = Base::$shared + 5;
Child::$shared = Child::$shared + 1;
echo Base::$shared, ",", Child::$shared, ";";
Base::$tag = "changed";
echo Base::$tag, ",", Child::$tag, ";";
Base::$tag = Base::$tag . "!";
echo Base::$tag, ";";
Counter::tick(); Counter::tick(); Counter::tick();
echo Counter::$n, ";";
Counter::reset();
echo Counter::$n, ";";
Base::$ratio = Base::$ratio * 2;
Base::$on = true;
echo Base::$ratio, ",", Base::$on ? "y" : "n", ";";
echo count(Scoped::$log), ",", count(Scoped::$seeded), ",", Scoped::$seeded[1], ";";
echo Scoped::note(11), ",", Scoped::note(22), ",", count(Scoped::$log), ";";
echo Late::bump(), ",", Late::bump(), ",", Late::$shared, ",", Scoped::$shared, ";";
Scoped::$seeded[1] = Scoped::$seeded[1] + 4;
echo Scoped::$seeded[1], "\n";
"##;
const STREAM_EXT_PHP: &str = r##"<?php
file_put_contents("greet.txt", "hi!");
$h = fopen("greet.txt", "r");
echo "fgetc: ";
while (!feof($h)) {
    $c = fgetc($h);
    if ($c !== false) {
        echo $c;
    }
}
echo "\n";
fclose($h);

echo "readfile: ";
$bytes = readfile("greet.txt");
echo " (" . $bytes . " bytes)\n";

$h = fopen("locked.txt", "w");
if (flock($h, LOCK_EX)) {
    fwrite($h, "exclusive write\n");
    flock($h, LOCK_UN);
}
fclose($h);
echo "locked file: " . file_get_contents("locked.txt");

$tmp = tmpfile();
fwrite($tmp, "ephemeral\n");
rewind($tmp);
echo "tmpfile contents: " . fread($tmp, 64);
fclose($tmp);

unlink("greet.txt");
unlink("locked.txt");
echo "done\n";
"##;
const ZLIB_PROBE: &str = r#"<?php
// fixed: 288 bytes -> 40, first block BTYPE=1
$c = "\x4b\xcd\x49\x2d\xc8\x48\x56\x48\xce\xcf\x2d\xc8\xcc\x49\x2d\x56\x08\xf0\x08\x50\x28\xc9\x57\xc8\x4b\x2c\xc9\x2c\x4b\x05\x0a\xa7\xa4\xea\x29\xa4\x8e\x60\x35\x00";
$want = "\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20";
$got = gzinflate($c);
echo "fixed=", ($got === $want ? "ok" : "MISMATCH"), "\n";
// dynamic-prose: 3000 bytes -> 1315, first block BTYPE=2
$c = "\x8d\x56\xdb\x6e\xdb\x38\x10\x7d\xe7\x57\x0c\xda\x97\x26\xb0\x94\x6b\xd3\x22\x45\x1f\xb2\x45\x80\x2d\x90\xb6\x41\xdd\xcb\xc3\x62\x51\xd1\x12\x63\xb1\xa6\x48\x2d\x49\xc5\x31\x90\x8f\xdf\x33\xa2\xe4\xd8\x5d\xbb\xd8\x07\xc3\x22\x39\x37\xce\x9c\x39\xc3\x2c\xcb\x44\xd4\xd1\xa8\x4b\x7a\xf6\x45\xfa\xb9\x8a\x81\xa4\xad\xa8\xf4\x2e\x84\xac\x74\x4d\xab\x8d\x8c\xda\xd9\x67\xa2\x52\xa1\xf4\xba\xe5\x05\x0b\xd7\x8a\x42\xd7\xb6\xce\x47\x55\x51\xec\x55\xa9\x91\xd1\xeb\x87\x09\xd5\x6e\x49\xd1\x51\x50\x46\x95\x91\xe4\x78\xbc\xd4\xb1\xa6\x2c\x4b\xab\x49\xef\x27\xc2\x8c\x2c\x4b\xd5\x6e\x58\x09\xad\x32\x46\xdb\x79\xc8\x9f\x89\xa0\x2b\x35\x93\xfe\x52\x10\x39\x5f\x29\x7f\x49\xe7\x22\x43\xcc\x02\xa6\xdb\xba\xa4\x14\xa1\x0a\xec\xce\x22\xd0\x7b\x85\x20\xca\x5a\x5b\x85\xa3\x4a\xd1\x9d\xf3\xf0\x7f\xa7\x1f\x60\x3e\xc0\xb6\xbb\xc3\xc2\x87\x98\x95\x46\x86\x30\x78\x0c\xb9\xb8\x32\x66\xd4\x8f\x63\x1a\xbc\x22\xf5\x4f\x27\xcd\x25\x5b\x50\x32\x76\xd8\xd0\x81\xac\x8b\xb0\x6d\x39\x32\x0f\xab\x95\x83\xaf\xce\x46\x6d\x48\xe3\x8a\xce\x2f\x02\x39\x2b\xd4\xbd\xf2\x2b\xe2\x33\xb8\xc4\x2d\x9b\x9c\xae\x87\x90\xa5\x25\x69\x82\x1b\xaf\xab\x1e\x5a\xe5\x75\xa3\x6c\x94\x86\x5a\x64\x1b\x31\x37\xb0\xd1\x45\x76\x01\x5d\x1d\x44\x4a\x6c\x4e\xc5\x52\x86\xe6\xec\x34\xc3\x9f\x2e\x38\x18\x76\x10\xba\xb2\x1e\x8c\x5d\x72\x0c\x9b\x39\x91\xf4\x5d\xcd\xae\x42\x50\xcd\xcc\xac\xa8\x71\x55\x67\x94\xf0\x12\x01\x79\x58\x46\x24\xbb\x92\xc6\x85\x81\xed\xca\x95\x1d\x87\xd5\xa7\xae\x95\xd0\x52\xb0\x31\x53\xc6\x2d\x73\x21\x9e\x3f\xa7\xe9\xee\xfa\x0b\xf1\x48\x09\x4b\xf4\x48\xb7\xc3\x85\xf0\x79\xe5\xe1\x23\x02\x11\x9c\xc8\x47\xf1\x88\x3a\xae\x7f\x50\x29\x10\x83\x0b\x99\x94\x10\xbb\x38\x2f\xa0\x80\x8d\x4f\x53\x56\xfc\xfc\xe1\xe2\x9c\x5e\x5c\xb5\xad\x51\x34\xd5\x46\x23\xfd\x07\xd4\xeb\x68\xd6\xf0\x4d\x92\xd7\x90\xae\xd4\xbd\x2e\xd5\x5a\x69\x2d\x14\x74\xb3\x2d\x38\xd5\x4d\x87\xd8\x80\x8f\x2d\x59\x00\xaf\x7b\xd8\x0c\xe2\x86\x37\x76\xc9\x3c\xbc\xbe\xf8\xb1\x2d\x82\x9d\xac\x97\x11\x7f\xac\x10\xc8\x9d\xec\x4c\xec\x11\x3e\x54\xc4\xaf\xb1\xc5\x9b\x87\x87\xb5\x0b\xf1\xf0\x90\x4b\xe6\x3b\xcb\xb5\x9c\x40\x8b\x13\x84\x8c\xca\x2e\x3a\xa4\x53\x97\xd2\x98\x55\x2e\xb8\xdd\x9e\x4a\xf5\x69\x7a\x94\x7c\x6e\x62\x95\x6d\x6e\x62\xfb\xa9\x3b\x07\xf4\xf4\x35\xbb\xde\x44\xdb\xa0\xfe\xff\x0a\x46\xd3\x88\x1e\x08\xbf\x56\x6e\xac\xde\x16\x32\x1f\xb7\x60\x77\x44\xdf\xaf\xa6\xef\xe9\xd6\xa3\x36\x6a\x49\x27\x38\x4e\xd2\xf8\xd8\x8c\xe7\x0d\x69\xcb\xa9\x32\x48\x02\xdd\xfe\x79\x7b\x74\xfd\xfe\x33\x01\x78\x3a\xae\x7a\x4c\xf2\x75\xe4\x0c\xf5\xc7\x7a\x0e\x34\x72\x2c\x62\xc7\x85\x48\xde\x4b\xd0\xd6\x20\x39\xb4\xac\xdc\x95\x1c\x9a\x77\xc0\x35\x20\xae\x72\x9a\x2a\x25\xfe\xda\x0c\x1b\x9e\xa3\xe6\x9e\xec\x23\xf8\xfb\xc5\xf3\x25\xa8\x68\x38\xcc\x86\xc3\x2c\x1d\x1e\xf4\x44\xd3\x97\xba\xf3\x1e\xb1\x98\x95\x40\x7c\x7d\xeb\x74\xfe\x4e\x96\xa9\xa9\x5c\xab\x6c\x8a\x7c\x68\xa0\x9e\x20\x41\x75\x6b\x8e\x14\xa2\x28\x0a\x78\xa9\x47\x82\x1b\xe9\x92\xb6\x80\x49\x35\x28\xd2\xe5\x6d\xdd\xee\x91\x4b\xe0\xdc\x2f\xf6\x76\xab\xd9\x7e\x63\x6e\xdd\x60\xd8\x52\x0d\xa0\x1a\x22\xa3\xd2\xe8\xd9\xc0\x26\x7b\xb5\xd6\x1d\xf7\x5b\x4d\x5c\x17\xed\xe2\x30\x18\x38\x7b\xa1\x45\xaa\x2a\x7a\x51\xac\x2d\x7d\xbb\xba\xf9\x7a\x5d\x1c\x24\x4e\xb2\x86\x39\xea\xe9\xf4\xed\x78\x9a\x28\x93\xc9\x37\x25\xf6\x6a\x1c\x29\xeb\x59\x02\xa0\xc8\x35\x4d\x0e\x23\x07\x30\x60\x9a\x46\x89\xd7\x62\x13\x86\xa0\xe9\x2a\xae\x09\x07\x74\x73\xf3\xed\x43\x16\xe2\x0a\xc4\x83\x1e\x02\x32\x27\x04\xe6\x9e\x75\xda\x54\x22\x8d\x43\xb8\x05\x02\x22\x0a\xcb\x10\x70\x89\x59\x9d\x33\x65\x2d\x35\x9a\x7a\xa1\x54\xdb\x07\x06\x8b\x97\xdc\x68\xef\xa4\x75\x96\xdb\x9a\x1b\x8c\xc7\xc0\x7a\xfc\x6d\x34\xd6\x4e\x3a\x1c\x77\x7a\x16\x9b\x50\x31\x1c\x65\x92\x79\x31\xab\xa4\x5f\x6a\x5b\xec\xa0\xc5\xb4\x1a\xec\xfc\x47\x0f\x87\xc5\x1e\x9a\x1c\x77\x12\x4f\xee\x73\xbc\x25\x54\xec\x61\xd1\x71\xe7\x57\x13\x9d\x5d\x58\xb7\xb4\x59\x3a\x9e\xdb\xae\xd8\x4d\xb1\x45\xfa\xdc\x2b\xff\x0b\xfb\x6c\xae\xdb\x13\x76\x38\x6c\x8c\xfa\xbd\xe0\xb0\xcd\x26\x18\x34\xfb\x7b\x5f\xf4\xfc\xbb\xed\x64\x44\x3a\xc8\x17\xfc\x62\xb3\xad\xd7\x03\xe6\xb0\x45\xf7\xcb\x8a\xa7\x3f\x83\xbf\x6f\xf2\x24\x22\x46\x0e\x19\x30\x7d\xef\x16\x23\xda\xc2\x0a\x4a\x0d\x0d\x02\x00\x12\x4b\xe0\xaa\x0b\xe5\x27\x3c\x26\xd8\x52\xd8\x9e\xe9\x22\xf5\x12\x9a\x22\x5f\xca\x58\x1c\xf1\x1f\xae\x74\x00\x7b\xde\x75\xf3\xd4\x56\x95\xaa\x80\x38\xc6\x58\x11\x7c\x79\xc4\x43\x7e\xae\xec\x8f\x74\xf9\x99\x2c\x17\xca\x56\x13\x5a\xd6\xba\xac\x05\x3f\x6d\x30\xf6\xd3\x8c\x0a\xb2\x51\xc4\x2c\x1c\x9f\xe6\xcf\x20\x1f\xa8\x0b\x60\x4d\x4e\xcc\x53\x2a\x36\xdf\x32\xb9\xb8\xf5\x88\xad\xe4\x07\x23\x71\x3a\x41\x83\x20\x5c\x65\xd1\x71\xfd\x1e\x44\x53\xdf\x6a\x9b\xb5\xde\x95\x0a\xbc\xfc\xce\x61\xd4\xdc\x4b\xa3\xab\x24\xc3\x4f\x46\xd1\x27\x1e\x95\x08\xca\x17\xc9\xe3\xd3\x85\x78\x86\x66\x9b\x83\xe1\xa7\x9b\x71\x24\x73\xaf\xd0\x92\xb0\x90\x5e\x5d\xa2\x38\x7e\x79\xfc\x72\xf6\xfa\xec\x95\xac\x8a\x37\xfd\x2b\xa9\x56\xe5\x02\x37\xcd\x5a\x6e\xd3\xef\xf0\x80\x7c\xbf\xca\x4f\xf3\x93\x49\xbf\x8a\xb8\x06\x9d\xbf\xca\x8f\xf3\xd3\x01\x27\x19\xb7\x75\x28\xc4\x49\x7e\xfa\xf2\x3c\x3f\x9e\xd0\x47\x7e\x2c\x9d\x5e\xe4\x67\xbc\xe0\x52\x7d\x59\xb5\x6a\xda\xb3\x02\x5d\x40\xf1\x0c\x0f\xb6\x81\xfb\x6c\x8b\x4c\x83\xdc\x16\x72\x3e\xa4\xd6\xab\x80\xe7\x01\x2a\x8f\x8c\x37\x0d\x6b\x0f\x95\x64\x1a\x61\xcb\xf9\xcf\x40\xa7\xc7\x78\xf6\x92\x55\x4b\xe5\x41\x6c\x5f\xc1\x7f\x8b\x34\xe8\xff\x05";
$want = "\x2d\x2d\x2d\x0a\x74\x69\x74\x6c\x65\x3a\x20\x22\x54\x61\x72\x67\x65\x74\x73\x20\x61\x6e\x64\x20\x63\x72\x6f\x73\x73\x2d\x63\x6f\x6d\x70\x69\x6c\x61\x74\x69\x6f\x6e\x22\x0a\x64\x65\x73\x63\x72\x69\x70\x74\x69\x6f\x6e\x3a\x20\x22\x54\x68\x65\x20\x73\x75\x70\x70\x6f\x72\x74\x65\x64\x20\x74\x61\x72\x67\x65\x74\x20\x6d\x61\x74\x72\x69\x78\x2c\x20\x68\x6f\x77\x20\x74\x6f\x20\x73\x65\x6c\x65\x63\x74\x20\x61\x20\x74\x61\x72\x67\x65\x74\x20\x77\x69\x74\x68\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x2c\x20\x61\x6e\x64\x20\x74\x68\x65\x20\x61\x63\x63\x65\x70\x74\x65\x64\x20\x74\x61\x72\x67\x65\x74\x20\x73\x70\x65\x6c\x6c\x69\x6e\x67\x73\x2e\x22\x0a\x73\x69\x64\x65\x62\x61\x72\x3a\x0a\x20\x20\x6f\x72\x64\x65\x72\x3a\x20\x34\x0a\x2d\x2d\x2d\x0a\x0a\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x6d\x61\x63\x68\x69\x6e\x65\x20\x63\x6f\x64\x65\x20\x66\x6f\x72\x20\x61\x20\x66\x69\x78\x65\x64\x20\x73\x65\x74\x20\x6f\x66\x20\x66\x69\x72\x73\x74\x2d\x63\x6c\x61\x73\x73\x20\x74\x61\x72\x67\x65\x74\x73\x2e\x0a\x41\x6c\x6c\x20\x6e\x61\x74\x69\x76\x65\x20\x74\x61\x72\x67\x65\x74\x73\x20\x61\x72\x65\x20\x65\x71\x75\x61\x6c\x3a\x20\x61\x20\x66\x65\x61\x74\x75\x72\x65\x20\x69\x73\x20\x6e\x6f\x74\x20\x63\x6f\x6e\x73\x69\x64\x65\x72\x65\x64\x20\x64\x6f\x6e\x65\x20\x75\x6e\x74\x69\x6c\x20\x69\x74\x20\x77\x6f\x72\x6b\x73\x20\x6f\x6e\x0a\x65\x76\x65\x72\x79\x20\x6f\x6e\x65\x20\x6f\x66\x20\x74\x68\x65\x6d\x2e\x20\x45\x6c\x65\x70\x68\x63\x20\x63\x61\x6e\x20\x61\x6c\x73\x6f\x20\x74\x61\x72\x67\x65\x74\x20\x65\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x20\x70\x6c\x61\x74\x66\x6f\x72\x6d\x73\x20\x6f\x75\x74\x73\x69\x64\x65\x20\x74\x68\x69\x73\x0a\x6d\x61\x74\x72\x69\x78\x2e\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x69\x73\x20\x6f\x6e\x65\x20\x73\x75\x63\x68\x20\x74\x61\x72\x67\x65\x74\x3a\x20\x69\x74\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x74\x6f\x20\x61\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x6d\x6f\x64\x75\x6c\x65\x0a\x72\x61\x74\x68\x65\x72\x20\x74\x68\x61\x6e\x20\x6e\x61\x74\x69\x76\x65\x20\x6d\x61\x63\x68\x69\x6e\x65\x20\x63\x6f\x64\x65\x20\x61\x6e\x64\x20\x69\x73\x20\x64\x6f\x63\x75\x6d\x65\x6e\x74\x65\x64\x20\x73\x65\x70\x61\x72\x61\x74\x65\x6c\x79\x20\x62\x65\x6c\x6f\x77\x2e\x0a\x0a\x23\x23\x20\x53\x75\x70\x70\x6f\x72\x74\x65\x64\x20\x74\x61\x72\x67\x65\x74\x20\x6d\x61\x74\x72\x69\x78\x0a\x0a\x7c\x20\x54\x61\x72\x67\x65\x74\x20\x7c\x20\x50\x6c\x61\x74\x66\x6f\x72\x6d\x20\x7c\x20\x41\x72\x63\x68\x69\x74\x65\x63\x74\x75\x72\x65\x20\x7c\x0a\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x0a\x7c\x20\x60\x6d\x61\x63\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x6d\x61\x63\x4f\x53\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x28\x41\x70\x70\x6c\x65\x20\x53\x69\x6c\x69\x63\x6f\x6e\x29\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x69\x4f\x53\x20\x64\x65\x76\x69\x63\x65\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x73\x69\x6d\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x69\x4f\x53\x20\x53\x69\x6d\x75\x6c\x61\x74\x6f\x72\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x4c\x69\x6e\x75\x78\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x78\x38\x36\x5f\x36\x34\x60\x20\x7c\x20\x4c\x69\x6e\x75\x78\x20\x7c\x20\x78\x38\x36\x2d\x36\x34\x20\x7c\x0a\x0a\x42\x79\x20\x64\x65\x66\x61\x75\x6c\x74\x20\x74\x68\x65\x20\x63\x6f\x6d\x70\x69\x6c\x65\x72\x20\x74\x61\x72\x67\x65\x74\x73\x20\x74\x68\x65\x20\x2a\x2a\x68\x6f\x73\x74\x2a\x2a\x20\x69\x74\x20\x72\x75\x6e\x73\x20\x6f\x6e\x2c\x20\x64\x65\x74\x65\x63\x74\x65\x64\x20\x61\x75\x74\x6f\x6d\x61\x74\x69\x63\x61\x6c\x6c\x79\x2e\x0a\x54\x68\x65\x20\x6e\x61\x74\x69\x76\x65\x20\x6d\x61\x63\x4f\x53\x2f\x4c\x69\x6e\x75\x78\x20\x74\x61\x72\x67\x65\x74\x73\x20\x61\x72\x65\x20\x74\x68\x65\x20\x66\x69\x72\x73\x74\x2d\x63\x6c\x61\x73\x73\x20\x73\x75\x70\x70\x6f\x72\x74\x65\x64\x20\x6d\x61\x74\x72\x69\x78\x2e\x0a\x0a\x23\x23\x20\x45\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x20\x74\x61\x72\x67\x65\x74\x73\x0a\x0a\x7c\x20\x54\x61\x72\x67\x65\x74\x20\x7c\x20\x50\x6c\x61\x74\x66\x6f\x72\x6d\x20\x7c\x20\x41\x72\x63\x68\x69\x74\x65\x63\x74\x75\x72\x65\x20\x7c\x20\x53\x74\x61\x74\x75\x73\x20\x7c\x0a\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x0a\x7c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x7c\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x2f\x20\x57\x41\x53\x49\x20\x50\x72\x65\x76\x69\x65\x77\x20\x31\x20\x7c\x20\x77\x61\x73\x6d\x33\x32\x20\x7c\x20\x45\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x3b\x20\x69\x6e\x63\x6f\x6d\x70\x6c\x65\x74\x65\x20\x50\x48\x50\x2f\x45\x49\x52\x20\x70\x61\x72\x69\x74\x79\x20\x61\x6e\x64\x20\x70\x6f\x72\x74\x61\x62\x69\x6c\x69\x74\x79\x20\x67\x61\x74\x65\x73\x20\x7c\x0a\x0a\x45\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x20\x74\x61\x72\x67\x65\x74\x20\x61\x76\x61\x69\x6c\x61\x62\x69\x6c\x69\x74\x79\x20\x69\x73\x20\x6e\x6f\x74\x20\x61\x20\x66\x69\x72\x73\x74\x2d\x63\x6c\x61\x73\x73\x20\x73\x75\x70\x70\x6f\x72\x74\x20\x67\x75\x61\x72\x61\x6e\x74\x65\x65\x2e\x20\x53\x65\x65\x0a\x5b\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x70\x61\x72\x74\x69\x61\x6c\x20\x70\x61\x72\x69\x74\x79\x5d\x28\x23\x77\x65\x62\x61\x73\x73\x65\x6d\x62\x6c\x79\x2d\x70\x61\x72\x74\x69\x61\x6c\x2d\x70\x61\x72\x69\x74\x79\x29\x20\x66\x6f\x72\x20\x74\x68\x65\x20\x63\x75\x72\x72\x65\x6e\x74\x6c\x79\x0a\x74\x65\x73\x74\x65\x64\x20\x73\x75\x72\x66\x61\x63\x65\x20\x61\x6e\x64\x20\x6f\x70\x65\x6e\x20\x67\x61\x74\x65\x73\x2e\x0a\x0a\x23\x23\x20\x53\x65\x6c\x65\x63\x74\x69\x6e\x67\x20\x61\x20\x74\x61\x72\x67\x65\x74\x0a\x0a\x60\x60\x60\x62\x61\x73\x68\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x6c\x69\x6e\x75\x78\x2d\x61\x61\x72\x63\x68\x36\x34\x20\x68\x65\x6c\x6c\x6f\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x6c\x69\x6e\x75\x78\x2d\x78\x38\x36\x5f\x36\x34\x20\x68\x65\x6c\x6c\x6f\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x3d\x6d\x61\x63\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x20\x68\x65\x6c\x6c\x6f\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x69\x6f\x73\x2d\x61\x72\x6d\x36\x34\x20\x2d\x2d\x65\x6d\x69\x74\x20\x73\x74\x61\x74\x69\x63\x6c\x69\x62\x20\x6d\x6f\x64\x75\x6c\x65\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x69\x6f\x73\x2d\x73\x69\x6d\x2d\x61\x72\x6d\x36\x34\x20\x2d\x2d\x65\x6d\x69\x74\x20\x73\x74\x61\x74\x69\x63\x6c\x69\x62\x20\x6d\x6f\x64\x75\x6c\x65\x2e\x70\x68\x70\x0a\x60\x60\x60\x0a\x0a\x42\x6f\x74\x68\x20\x74\x68\x65\x20\x73\x70\x61\x63\x65\x64\x20\x28\x60\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x56\x41\x4c\x55\x45\x60\x29\x20\x61\x6e\x64\x20\x69\x6e\x6c\x69\x6e\x65\x20\x28\x60\x2d\x2d\x74\x61\x72\x67\x65\x74\x3d\x56\x41\x4c\x55\x45\x60\x29\x20\x66\x6f\x72\x6d\x73\x20\x77\x6f\x72\x6b\x2e\x0a\x0a\x23\x23\x20\x41\x63\x63\x65\x70\x74\x65\x64\x20\x73\x70\x65\x6c\x6c\x69\x6e\x67\x73\x0a\x0a\x45\x61\x63\x68\x20\x74\x61\x72\x67\x65\x74\x20\x61\x63\x63\x65\x70\x74\x73\x20\x73\x65\x76\x65\x72\x61\x6c\x20\x73\x70\x65\x6c\x6c\x69\x6e\x67\x73\x2c\x20\x69\x6e\x63\x6c\x75\x64\x69\x6e\x67\x20\x74\x68\x65\x20\x4c\x4c\x56\x4d\x2d\x73\x74\x79\x6c\x65\x20\x74\x72\x69\x70\x6c\x65\x2c\x20\x73\x6f\x20\x62\x75\x69\x6c\x64\x0a\x73\x63\x72\x69\x70\x74\x73\x20\x77\x72\x69\x74\x74\x65\x6e\x20\x66\x6f\x72\x20\x6f\x74\x68\x65\x72\x20\x74\x6f\x6f\x6c\x63\x68\x61\x69\x6e\x73\x20\x6b\x65\x65\x70\x20\x77\x6f\x72\x6b\x69\x6e\x67\x3a\x0a\x0a\x7c\x20\x43\x61\x6e\x6f\x6e\x69\x63\x61\x6c\x20\x7c\x20\x41\x6c\x73\x6f\x20\x61\x63\x63\x65\x70\x74\x65\x64\x20\x7c\x0a\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x0a\x7c\x20\x60\x6d\x61\x63\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x60\x6d\x61\x63\x6f\x73\x2d\x61\x72\x6d\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x61\x70\x70\x6c\x65\x2d\x64\x61\x72\x77\x69\x6e\x60\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x60\x69\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x61\x70\x70\x6c\x65\x2d\x69\x6f\x73\x60\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x73\x69\x6d\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x60\x69\x6f\x73\x2d\x73\x69\x6d\x75\x6c\x61\x74\x6f\x72\x2d\x61\x72\x6d\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x61\x70\x70\x6c\x65\x2d\x69\x6f\x73\x2d\x73\x69\x6d\x75\x6c\x61\x74\x6f\x72\x60\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x61\x72\x6d\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x75\x6e\x6b\x6e\x6f\x77\x6e\x2d\x6c\x69\x6e\x75\x78\x2d\x67\x6e\x75\x60\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x78\x38\x36\x5f\x36\x34\x60\x20\x7c\x20\x60\x78\x38\x36\x5f\x36\x34\x2d\x75\x6e\x6b\x6e\x6f\x77\x6e\x2d\x6c\x69\x6e\x75\x78\x2d\x67\x6e\x75\x60\x20\x7c\x0a\x7c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x7c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x70\x31\x60\x2c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x75\x6e\x6b\x6e\x6f\x77\x6e\x2d\x77\x61\x73\x69\x60\x2c\x20\x60\x77\x61\x73\x6d\x60\x20\x7c\x0a\x0a\x23\x23\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x70\x61\x72\x74\x69\x61\x6c\x20\x70\x61\x72\x69\x74\x79\x0a\x0a\x54\x68\x65\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x74\x61\x72\x67\x65\x74\x20\x69\x73\x20\x61\x20\x6e\x6f\x6e\x2d\x6e\x61\x74\x69\x76\x65\x20\x74\x61\x72\x67\x65\x74\x3a\x20\x69\x6e\x73\x74\x65\x61\x64\x20\x6f\x66\x20\x65\x6d\x69\x74\x74\x69\x6e\x67\x20\x6e\x61\x74\x69\x76\x65\x0a\x61\x73\x73\x65\x6d\x62\x6c\x79\x20\x61\x6e\x64\x20\x69\x6e\x76\x6f\x6b\x69\x6e\x67\x20\x74\x68\x65\x20\x73\x79\x73\x74\x65\x6d\x20\x61\x73\x73\x65\x6d\x62\x6c\x65\x72\x20\x61\x6e\x64\x20\x6c\x69\x6e\x6b\x65\x72\x2c\x20\x69\x74\x20\x65\x6d\x69\x74\x73\x20\x61\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x0a\x6d\x6f\x64\x75\x6c\x65\x20\x28\x60\x2e\x77\x61\x74\x60\x2f\x60\x2e\x77\x61\x73\x6d\x60\x29\x20\x74\x68\x72\x6f\x75\x67\x68\x20\x74\x68\x65\x20\x64\x65\x64\x69\x63\x61\x74\x65\x64\x20\x60\x73\x72\x63\x2f\x63\x6f\x64\x65\x67\x65\x6e\x5f\x77\x61\x73\x6d\x60\x20\x62\x61\x63\x6b\x65\x6e\x64\x2c\x20\x77\x68\x69\x63\x68\x0a\x63\x6f\x6e\x73\x75\x6d\x65\x73\x20\x74\x68\x65\x20\x73\x61\x6d\x65\x20\x45\x49\x52\x20\x74\x68\x65\x20\x6e\x61\x74\x69\x76\x65\x20\x62\x61\x63\x6b\x65\x6e\x64\x73\x20\x75\x73\x65\x2e\x20\x54\x68\x65\x20\x74\x61\x72\x67\x65\x74\x20\x69\x73\x20\x65\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x2e\x0a\x50\x72\x6f\x64\x75\x63\x74\x69\x6f\x6e\x20\x61\x72\x74\x69\x66\x61\x63\x74\x20\x67\x65\x6e\x65\x72\x61\x74\x69\x6f\x6e\x20\x70\x65\x72\x66\x6f\x72\x6d\x73\x20\x69\x6e\x2d\x70\x72\x6f\x63\x65\x73\x73\x20\x43\x6f\x72\x65\x20\x76\x61\x6c\x69\x64\x61\x74\x69\x6f\x6e\x20\x77\x69\x74\x68\x0a\x60\x77\x61\x73\x6d\x70\x61\x72\x73\x65\x72\x60\x2e\x20\x54\x68\x65\x20\x64\x65\x64\x69\x63\x61\x74\x65\x64\x20\x68\x6f\x73\x74\x2d\x70\x6f\x72\x74\x61\x62\x69\x6c\x69\x74\x79\x20\x6a\x6f\x62\x20\x69\x73\x20\x67\x72\x65\x65\x6e\x20\x6f\x6e\x20\x45\x6c\x65\x70\x68\x63\x0a\x60\x30\x35\x30\x35\x62\x38\x33\x37\x61\x64\x60\x3b\x20\x69\x74\x20\x63\x68\x65\x63\x6b\x73\x75\x6d\x2d\x70\x69\x6e\x73\x20\x57\x61\x73\x6d\x65\x72\x20\x37\x2e\x32\x2e\x31\x2c\x20\x57\x61\x73\x6d\x74\x69\x6d\x65\x20\x34\x37\x2e\x30\x2e\x32\x2c\x20\x60\x77\x61\x73\x6d\x2d\x74\x6f\x6f\x6c\x73\x60\x0a\x31\x2e\x32\x35\x34\x2e\x30\x2c\x20\x4e\x6f\x64\x65\x20\x32\x36\x2e\x33\x2e\x30\x2c\x20\x61\x6e\x64\x20\x54\x79\x70\x65\x53\x63\x72\x69\x70\x74\x20\x36\x2e\x30\x2e\x33\x2e\x20\x60\x2d\x2d\x65\x6d\x69\x74\x20\x6e\x70\x6d\x60\x20\x70\x61\x63\x6b\x61\x67\x65\x73\x20\x74\x68\x65\x20\x72\x65\x73\x75\x6c\x74\x69\x6e\x67\x0a\x63\x6f\x6d\x6d\x61\x6e\x64\x20\x6d\x6f\x64\x75\x6c\x65\x20\x66\x6f\x72\x20\x4e\x6f\x64\x65\x2e\x6a\x73\x20\x32\x30\x20\x6f\x72\x20\x6e\x65\x77\x65\x72\x2e\x0a\x0a\x55\x6e\x6c\x69\x6b\x65\x20\x74\x68\x65\x20";
$got = gzinflate($c);
echo "dynamic-prose=", ($got === $want ? "ok" : "MISMATCH"), "\n";
// dynamic-json: 1920 bytes -> 64, first block BTYPE=1
$c = "\xab\x56\xca\x4b\xcc\x4d\x55\xb2\x52\x4a\xcd\x49\x2d\xc8\x48\x56\xd2\x51\xca\xce\xcc\x4b\x01\xf2\x93\xf3\x73\x0b\x32\x73\x52\x8b\x80\x22\x39\x89\x79\xe9\x40\x91\x82\x8c\x02\xa5\xda\xea\x51\xf5\xa3\xea\x47\xd5\x8f\xaa\x1f\x55\x3f\xaa\x7e\x54\x3d\xc5\xea\x01";
$want = "\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d\x7b\x22\x6e\x61\x6d\x65\x22\x3a\x22\x65\x6c\x65\x70\x68\x63\x22\x2c\x22\x6b\x69\x6e\x64\x22\x3a\x22\x63\x6f\x6d\x70\x69\x6c\x65\x72\x22\x2c\x22\x6c\x61\x6e\x67\x22\x3a\x22\x70\x68\x70\x22\x7d";
$got = gzinflate($c);
echo "dynamic-json=", ($got === $want ? "ok" : "MISMATCH"), "\n";
// stored: 288 bytes -> 293, first block BTYPE=0
$c = "\x01\x20\x01\xdf\xfe\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20";
$want = "\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x50\x48\x50\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x63\x6f\x64\x65\x2e\x20";
$got = gzinflate($c);
echo "stored=", ($got === $want ? "ok" : "MISMATCH"), "\n";
$c = "\x78\x9c\x8d\x56\xdb\x6e\xdb\x38\x10\x7d\xe7\x57\x0c\xda\x97\x26\xb0\x94\x6b\xd3\x22\x45\x1f\xb2\x45\x80\x2d\x90\xb6\x41\xdd\xcb\xc3\x62\x51\xd1\x12\x63\xb1\xa6\x48\x2d\x49\xc5\x31\x90\x8f\xdf\x33\xa2\xe4\xd8\x5d\xbb\xd8\x07\xc3\x22\x39\x37\xce\x9c\x39\xc3\x2c\xcb\x44\xd4\xd1\xa8\x4b\x7a\xf6\x45\xfa\xb9\x8a\x81\xa4\xad\xa8\xf4\x2e\x84\xac\x74\x4d\xab\x8d\x8c\xda\xd9\x67\xa2\x52\xa1\xf4\xba\xe5\x05\x0b\xd7\x8a\x42\xd7\xb6\xce\x47\x55\x51\xec\x55\xa9\x91\xd1\xeb\x87\x09\xd5\x6e\x49\xd1\x51\x50\x46\x95\x91\xe4\x78\xbc\xd4\xb1\xa6\x2c\x4b\xab\x49\xef\x27\xc2\x8c\x2c\x4b\xd5\x6e\x58\x09\xad\x32\x46\xdb\x79\xc8\x9f\x89\xa0\x2b\x35\x93\xfe\x52\x10\x39\x5f\x29\x7f\x49\xe7\x22\x43\xcc\x02\xa6\xdb\xba\xa4\x14\xa1\x0a\xec\xce\x22\xd0\x7b\x85\x20\xca\x5a\x5b\x85\xa3\x4a\xd1\x9d\xf3\xf0\x7f\xa7\x1f\x60\x3e\xc0\xb6\xbb\xc3\xc2\x87\x98\x95\x46\x86\x30\x78\x0c\xb9\xb8\x32\x66\xd4\x8f\x63\x1a\xbc\x22\xf5\x4f\x27\xcd\x25\x5b\x50\x32\x76\xd8\xd0\x81\xac\x8b\xb0\x6d\x39\x32\x0f\xab\x95\x83\xaf\xce\x46\x6d\x48\xe3\x8a\xce\x2f\x02\x39\x2b\xd4\xbd\xf2\x2b\xe2\x33\xb8\xc4\x2d\x9b\x9c\xae\x87\x90\xa5\x25\x69\x82\x1b\xaf\xab\x1e\x5a\xe5\x75\xa3\x6c\x94\x86\x5a\x64\x1b\x31\x37\xb0\xd1\x45\x76\x01\x5d\x1d\x44\x4a\x6c\x4e\xc5\x52\x86\xe6\xec\x34\xc3\x9f\x2e\x38\x18\x76\x10\xba\xb2\x1e\x8c\x5d\x72\x0c\x9b\x39\x91\xf4\x5d\xcd\xae\x42\x50\xcd\xcc\xac\xa8\x71\x55\x67\x94\xf0\x12\x01\x79\x58\x46\x24\xbb\x92\xc6\x85\x81\xed\xca\x95\x1d\x87\xd5\xa7\xae\x95\xd0\x52\xb0\x31\x53\xc6\x2d\x73\x21\x9e\x3f\xa7\xe9\xee\xfa\x0b\xf1\x48\x09\x4b\xf4\x48\xb7\xc3\x85\xf0\x79\xe5\xe1\x23\x02\x11\x9c\xc8\x47\xf1\x88\x3a\xae\x7f\x50\x29\x10\x83\x0b\x99\x94\x10\xbb\x38\x2f\xa0\x80\x8d\x4f\x53\x56\xfc\xfc\xe1\xe2\x9c\x5e\x5c\xb5\xad\x51\x34\xd5\x46\x23\xfd\x07\xd4\xeb\x68\xd6\xf0\x4d\x92\xd7\x90\xae\xd4\xbd\x2e\xd5\x5a\x69\x2d\x14\x74\xb3\x2d\x38\xd5\x4d\x87\xd8\x80\x8f\x2d\x59\x00\xaf\x7b\xd8\x0c\xe2\x86\x37\x76\xc9\x3c\xbc\xbe\xf8\xb1\x2d\x82\x9d\xac\x97\x11\x7f\xac\x10\xc8\x9d\xec\x4c\xec\x11\x3e\x54\xc4\xaf\xb1\xc5\x9b\x87\x87\xb5\x0b\xf1\xf0\x90\x4b\xe6\x3b\xcb\xb5\x9c\x40\x8b\x13\x84\x8c\xca\x2e\x3a\xa4\x53\x97\xd2\x98\x55\x2e\xb8\xdd\x9e\x4a\xf5\x69\x7a\x94\x7c\x6e\x62\x95\x6d\x6e\x62\xfb\xa9\x3b\x07\xf4\xf4\x35\xbb\xde\x44\xdb\xa0\xfe\xff\x0a\x46\xd3\x88\x1e\x08\xbf\x56\x6e\xac\xde\x16\x32\x1f\xb7\x60\x77\x44\xdf\xaf\xa6\xef\xe9\xd6\xa3\x36\x6a\x49\x27\x38\x4e\xd2\xf8\xd8\x8c\xe7\x0d\x69\xcb\xa9\x32\x48\x02\xdd\xfe\x79\x7b\x74\xfd\xfe\x33\x01\x78\x3a\xae\x7a\x4c\xf2\x75\xe4\x0c\xf5\xc7\x7a\x0e\x34\x72\x2c\x62\xc7\x85\x48\xde\x4b\xd0\xd6\x20\x39\xb4\xac\xdc\x95\x1c\x9a\x77\xc0\x35\x20\xae\x72\x9a\x2a\x25\xfe\xda\x0c\x1b\x9e\xa3\xe6\x9e\xec\x23\xf8\xfb\xc5\xf3\x25\xa8\x68\x38\xcc\x86\xc3\x2c\x1d\x1e\xf4\x44\xd3\x97\xba\xf3\x1e\xb1\x98\x95\x40\x7c\x7d\xeb\x74\xfe\x4e\x96\xa9\xa9\x5c\xab\x6c\x8a\x7c\x68\xa0\x9e\x20\x41\x75\x6b\x8e\x14\xa2\x28\x0a\x78\xa9\x47\x82\x1b\xe9\x92\xb6\x80\x49\x35\x28\xd2\xe5\x6d\xdd\xee\x91\x4b\xe0\xdc\x2f\xf6\x76\xab\xd9\x7e\x63\x6e\xdd\x60\xd8\x52\x0d\xa0\x1a\x22\xa3\xd2\xe8\xd9\xc0\x26\x7b\xb5\xd6\x1d\xf7\x5b\x4d\x5c\x17\xed\xe2\x30\x18\x38\x7b\xa1\x45\xaa\x2a\x7a\x51\xac\x2d\x7d\xbb\xba\xf9\x7a\x5d\x1c\x24\x4e\xb2\x86\x39\xea\xe9\xf4\xed\x78\x9a\x28\x93\xc9\x37\x25\xf6\x6a\x1c\x29\xeb\x59\x02\xa0\xc8\x35\x4d\x0e\x23\x07\x30\x60\x9a\x46\x89\xd7\x62\x13\x86\xa0\xe9\x2a\xae\x09\x07\x74\x73\xf3\xed\x43\x16\xe2\x0a\xc4\x83\x1e\x02\x32\x27\x04\xe6\x9e\x75\xda\x54\x22\x8d\x43\xb8\x05\x02\x22\x0a\xcb\x10\x70\x89\x59\x9d\x33\x65\x2d\x35\x9a\x7a\xa1\x54\xdb\x07\x06\x8b\x97\xdc\x68\xef\xa4\x75\x96\xdb\x9a\x1b\x8c\xc7\xc0\x7a\xfc\x6d\x34\xd6\x4e\x3a\x1c\x77\x7a\x16\x9b\x50\x31\x1c\x65\x92\x79\x31\xab\xa4\x5f\x6a\x5b\xec\xa0\xc5\xb4\x1a\xec\xfc\x47\x0f\x87\xc5\x1e\x9a\x1c\x77\x12\x4f\xee\x73\xbc\x25\x54\xec\x61\xd1\x71\xe7\x57\x13\x9d\x5d\x58\xb7\xb4\x59\x3a\x9e\xdb\xae\xd8\x4d\xb1\x45\xfa\xdc\x2b\xff\x0b\xfb\x6c\xae\xdb\x13\x76\x38\x6c\x8c\xfa\xbd\xe0\xb0\xcd\x26\x18\x34\xfb\x7b\x5f\xf4\xfc\xbb\xed\x64\x44\x3a\xc8\x17\xfc\x62\xb3\xad\xd7\x03\xe6\xb0\x45\xf7\xcb\x8a\xa7\x3f\x83\xbf\x6f\xf2\x24\x22\x46\x0e\x19\x30\x7d\xef\x16\x23\xda\xc2\x0a\x4a\x0d\x0d\x02\x00\x12\x4b\xe0\xaa\x0b\xe5\x27\x3c\x26\xd8\x52\xd8\x9e\xe9\x22\xf5\x12\x9a\x22\x5f\xca\x58\x1c\xf1\x1f\xae\x74\x00\x7b\xde\x75\xf3\xd4\x56\x95\xaa\x80\x38\xc6\x58\x11\x7c\x79\xc4\x43\x7e\xae\xec\x8f\x74\xf9\x99\x2c\x17\xca\x56\x13\x5a\xd6\xba\xac\x05\x3f\x6d\x30\xf6\xd3\x8c\x0a\xb2\x51\xc4\x2c\x1c\x9f\xe6\xcf\x20\x1f\xa8\x0b\x60\x4d\x4e\xcc\x53\x2a\x36\xdf\x32\xb9\xb8\xf5\x88\xad\xe4\x07\x23\x71\x3a\x41\x83\x20\x5c\x65\xd1\x71\xfd\x1e\x44\x53\xdf\x6a\x9b\xb5\xde\x95\x0a\xbc\xfc\xce\x61\xd4\xdc\x4b\xa3\xab\x24\xc3\x4f\x46\xd1\x27\x1e\x95\x08\xca\x17\xc9\xe3\xd3\x85\x78\x86\x66\x9b\x83\xe1\xa7\x9b\x71\x24\x73\xaf\xd0\x92\xb0\x90\x5e\x5d\xa2\x38\x7e\x79\xfc\x72\xf6\xfa\xec\x95\xac\x8a\x37\xfd\x2b\xa9\x56\xe5\x02\x37\xcd\x5a\x6e\xd3\xef\xf0\x80\x7c\xbf\xca\x4f\xf3\x93\x49\xbf\x8a\xb8\x06\x9d\xbf\xca\x8f\xf3\xd3\x01\x27\x19\xb7\x75\x28\xc4\x49\x7e\xfa\xf2\x3c\x3f\x9e\xd0\x47\x7e\x2c\x9d\x5e\xe4\x67\xbc\xe0\x52\x7d\x59\xb5\x6a\xda\xb3\x02\x5d\x40\xf1\x0c\x0f\xb6\x81\xfb\x6c\x8b\x4c\x83\xdc\x16\x72\x3e\xa4\xd6\xab\x80\xe7\x01\x2a\x8f\x8c\x37\x0d\x6b\x0f\x95\x64\x1a\x61\xcb\xf9\xcf\x40\xa7\xc7\x78\xf6\x92\x55\x4b\xe5\x41\x6c\x5f\xc1\x7f\x8b\x34\xe8\xff\x05\x9f\x64\x13\x22";
$want = "\x2d\x2d\x2d\x0a\x74\x69\x74\x6c\x65\x3a\x20\x22\x54\x61\x72\x67\x65\x74\x73\x20\x61\x6e\x64\x20\x63\x72\x6f\x73\x73\x2d\x63\x6f\x6d\x70\x69\x6c\x61\x74\x69\x6f\x6e\x22\x0a\x64\x65\x73\x63\x72\x69\x70\x74\x69\x6f\x6e\x3a\x20\x22\x54\x68\x65\x20\x73\x75\x70\x70\x6f\x72\x74\x65\x64\x20\x74\x61\x72\x67\x65\x74\x20\x6d\x61\x74\x72\x69\x78\x2c\x20\x68\x6f\x77\x20\x74\x6f\x20\x73\x65\x6c\x65\x63\x74\x20\x61\x20\x74\x61\x72\x67\x65\x74\x20\x77\x69\x74\x68\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x2c\x20\x61\x6e\x64\x20\x74\x68\x65\x20\x61\x63\x63\x65\x70\x74\x65\x64\x20\x74\x61\x72\x67\x65\x74\x20\x73\x70\x65\x6c\x6c\x69\x6e\x67\x73\x2e\x22\x0a\x73\x69\x64\x65\x62\x61\x72\x3a\x0a\x20\x20\x6f\x72\x64\x65\x72\x3a\x20\x34\x0a\x2d\x2d\x2d\x0a\x0a\x65\x6c\x65\x70\x68\x63\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x74\x6f\x20\x6e\x61\x74\x69\x76\x65\x20\x6d\x61\x63\x68\x69\x6e\x65\x20\x63\x6f\x64\x65\x20\x66\x6f\x72\x20\x61\x20\x66\x69\x78\x65\x64\x20\x73\x65\x74\x20\x6f\x66\x20\x66\x69\x72\x73\x74\x2d\x63\x6c\x61\x73\x73\x20\x74\x61\x72\x67\x65\x74\x73\x2e\x0a\x41\x6c\x6c\x20\x6e\x61\x74\x69\x76\x65\x20\x74\x61\x72\x67\x65\x74\x73\x20\x61\x72\x65\x20\x65\x71\x75\x61\x6c\x3a\x20\x61\x20\x66\x65\x61\x74\x75\x72\x65\x20\x69\x73\x20\x6e\x6f\x74\x20\x63\x6f\x6e\x73\x69\x64\x65\x72\x65\x64\x20\x64\x6f\x6e\x65\x20\x75\x6e\x74\x69\x6c\x20\x69\x74\x20\x77\x6f\x72\x6b\x73\x20\x6f\x6e\x0a\x65\x76\x65\x72\x79\x20\x6f\x6e\x65\x20\x6f\x66\x20\x74\x68\x65\x6d\x2e\x20\x45\x6c\x65\x70\x68\x63\x20\x63\x61\x6e\x20\x61\x6c\x73\x6f\x20\x74\x61\x72\x67\x65\x74\x20\x65\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x20\x70\x6c\x61\x74\x66\x6f\x72\x6d\x73\x20\x6f\x75\x74\x73\x69\x64\x65\x20\x74\x68\x69\x73\x0a\x6d\x61\x74\x72\x69\x78\x2e\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x69\x73\x20\x6f\x6e\x65\x20\x73\x75\x63\x68\x20\x74\x61\x72\x67\x65\x74\x3a\x20\x69\x74\x20\x63\x6f\x6d\x70\x69\x6c\x65\x73\x20\x74\x6f\x20\x61\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x6d\x6f\x64\x75\x6c\x65\x0a\x72\x61\x74\x68\x65\x72\x20\x74\x68\x61\x6e\x20\x6e\x61\x74\x69\x76\x65\x20\x6d\x61\x63\x68\x69\x6e\x65\x20\x63\x6f\x64\x65\x20\x61\x6e\x64\x20\x69\x73\x20\x64\x6f\x63\x75\x6d\x65\x6e\x74\x65\x64\x20\x73\x65\x70\x61\x72\x61\x74\x65\x6c\x79\x20\x62\x65\x6c\x6f\x77\x2e\x0a\x0a\x23\x23\x20\x53\x75\x70\x70\x6f\x72\x74\x65\x64\x20\x74\x61\x72\x67\x65\x74\x20\x6d\x61\x74\x72\x69\x78\x0a\x0a\x7c\x20\x54\x61\x72\x67\x65\x74\x20\x7c\x20\x50\x6c\x61\x74\x66\x6f\x72\x6d\x20\x7c\x20\x41\x72\x63\x68\x69\x74\x65\x63\x74\x75\x72\x65\x20\x7c\x0a\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x0a\x7c\x20\x60\x6d\x61\x63\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x6d\x61\x63\x4f\x53\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x28\x41\x70\x70\x6c\x65\x20\x53\x69\x6c\x69\x63\x6f\x6e\x29\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x69\x4f\x53\x20\x64\x65\x76\x69\x63\x65\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x73\x69\x6d\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x69\x4f\x53\x20\x53\x69\x6d\x75\x6c\x61\x74\x6f\x72\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x4c\x69\x6e\x75\x78\x20\x7c\x20\x41\x52\x4d\x36\x34\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x78\x38\x36\x5f\x36\x34\x60\x20\x7c\x20\x4c\x69\x6e\x75\x78\x20\x7c\x20\x78\x38\x36\x2d\x36\x34\x20\x7c\x0a\x0a\x42\x79\x20\x64\x65\x66\x61\x75\x6c\x74\x20\x74\x68\x65\x20\x63\x6f\x6d\x70\x69\x6c\x65\x72\x20\x74\x61\x72\x67\x65\x74\x73\x20\x74\x68\x65\x20\x2a\x2a\x68\x6f\x73\x74\x2a\x2a\x20\x69\x74\x20\x72\x75\x6e\x73\x20\x6f\x6e\x2c\x20\x64\x65\x74\x65\x63\x74\x65\x64\x20\x61\x75\x74\x6f\x6d\x61\x74\x69\x63\x61\x6c\x6c\x79\x2e\x0a\x54\x68\x65\x20\x6e\x61\x74\x69\x76\x65\x20\x6d\x61\x63\x4f\x53\x2f\x4c\x69\x6e\x75\x78\x20\x74\x61\x72\x67\x65\x74\x73\x20\x61\x72\x65\x20\x74\x68\x65\x20\x66\x69\x72\x73\x74\x2d\x63\x6c\x61\x73\x73\x20\x73\x75\x70\x70\x6f\x72\x74\x65\x64\x20\x6d\x61\x74\x72\x69\x78\x2e\x0a\x0a\x23\x23\x20\x45\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x20\x74\x61\x72\x67\x65\x74\x73\x0a\x0a\x7c\x20\x54\x61\x72\x67\x65\x74\x20\x7c\x20\x50\x6c\x61\x74\x66\x6f\x72\x6d\x20\x7c\x20\x41\x72\x63\x68\x69\x74\x65\x63\x74\x75\x72\x65\x20\x7c\x20\x53\x74\x61\x74\x75\x73\x20\x7c\x0a\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x0a\x7c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x7c\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x2f\x20\x57\x41\x53\x49\x20\x50\x72\x65\x76\x69\x65\x77\x20\x31\x20\x7c\x20\x77\x61\x73\x6d\x33\x32\x20\x7c\x20\x45\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x3b\x20\x69\x6e\x63\x6f\x6d\x70\x6c\x65\x74\x65\x20\x50\x48\x50\x2f\x45\x49\x52\x20\x70\x61\x72\x69\x74\x79\x20\x61\x6e\x64\x20\x70\x6f\x72\x74\x61\x62\x69\x6c\x69\x74\x79\x20\x67\x61\x74\x65\x73\x20\x7c\x0a\x0a\x45\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x20\x74\x61\x72\x67\x65\x74\x20\x61\x76\x61\x69\x6c\x61\x62\x69\x6c\x69\x74\x79\x20\x69\x73\x20\x6e\x6f\x74\x20\x61\x20\x66\x69\x72\x73\x74\x2d\x63\x6c\x61\x73\x73\x20\x73\x75\x70\x70\x6f\x72\x74\x20\x67\x75\x61\x72\x61\x6e\x74\x65\x65\x2e\x20\x53\x65\x65\x0a\x5b\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x70\x61\x72\x74\x69\x61\x6c\x20\x70\x61\x72\x69\x74\x79\x5d\x28\x23\x77\x65\x62\x61\x73\x73\x65\x6d\x62\x6c\x79\x2d\x70\x61\x72\x74\x69\x61\x6c\x2d\x70\x61\x72\x69\x74\x79\x29\x20\x66\x6f\x72\x20\x74\x68\x65\x20\x63\x75\x72\x72\x65\x6e\x74\x6c\x79\x0a\x74\x65\x73\x74\x65\x64\x20\x73\x75\x72\x66\x61\x63\x65\x20\x61\x6e\x64\x20\x6f\x70\x65\x6e\x20\x67\x61\x74\x65\x73\x2e\x0a\x0a\x23\x23\x20\x53\x65\x6c\x65\x63\x74\x69\x6e\x67\x20\x61\x20\x74\x61\x72\x67\x65\x74\x0a\x0a\x60\x60\x60\x62\x61\x73\x68\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x6c\x69\x6e\x75\x78\x2d\x61\x61\x72\x63\x68\x36\x34\x20\x68\x65\x6c\x6c\x6f\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x6c\x69\x6e\x75\x78\x2d\x78\x38\x36\x5f\x36\x34\x20\x68\x65\x6c\x6c\x6f\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x3d\x6d\x61\x63\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x20\x68\x65\x6c\x6c\x6f\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x69\x6f\x73\x2d\x61\x72\x6d\x36\x34\x20\x2d\x2d\x65\x6d\x69\x74\x20\x73\x74\x61\x74\x69\x63\x6c\x69\x62\x20\x6d\x6f\x64\x75\x6c\x65\x2e\x70\x68\x70\x0a\x65\x6c\x65\x70\x68\x63\x20\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x69\x6f\x73\x2d\x73\x69\x6d\x2d\x61\x72\x6d\x36\x34\x20\x2d\x2d\x65\x6d\x69\x74\x20\x73\x74\x61\x74\x69\x63\x6c\x69\x62\x20\x6d\x6f\x64\x75\x6c\x65\x2e\x70\x68\x70\x0a\x60\x60\x60\x0a\x0a\x42\x6f\x74\x68\x20\x74\x68\x65\x20\x73\x70\x61\x63\x65\x64\x20\x28\x60\x2d\x2d\x74\x61\x72\x67\x65\x74\x20\x56\x41\x4c\x55\x45\x60\x29\x20\x61\x6e\x64\x20\x69\x6e\x6c\x69\x6e\x65\x20\x28\x60\x2d\x2d\x74\x61\x72\x67\x65\x74\x3d\x56\x41\x4c\x55\x45\x60\x29\x20\x66\x6f\x72\x6d\x73\x20\x77\x6f\x72\x6b\x2e\x0a\x0a\x23\x23\x20\x41\x63\x63\x65\x70\x74\x65\x64\x20\x73\x70\x65\x6c\x6c\x69\x6e\x67\x73\x0a\x0a\x45\x61\x63\x68\x20\x74\x61\x72\x67\x65\x74\x20\x61\x63\x63\x65\x70\x74\x73\x20\x73\x65\x76\x65\x72\x61\x6c\x20\x73\x70\x65\x6c\x6c\x69\x6e\x67\x73\x2c\x20\x69\x6e\x63\x6c\x75\x64\x69\x6e\x67\x20\x74\x68\x65\x20\x4c\x4c\x56\x4d\x2d\x73\x74\x79\x6c\x65\x20\x74\x72\x69\x70\x6c\x65\x2c\x20\x73\x6f\x20\x62\x75\x69\x6c\x64\x0a\x73\x63\x72\x69\x70\x74\x73\x20\x77\x72\x69\x74\x74\x65\x6e\x20\x66\x6f\x72\x20\x6f\x74\x68\x65\x72\x20\x74\x6f\x6f\x6c\x63\x68\x61\x69\x6e\x73\x20\x6b\x65\x65\x70\x20\x77\x6f\x72\x6b\x69\x6e\x67\x3a\x0a\x0a\x7c\x20\x43\x61\x6e\x6f\x6e\x69\x63\x61\x6c\x20\x7c\x20\x41\x6c\x73\x6f\x20\x61\x63\x63\x65\x70\x74\x65\x64\x20\x7c\x0a\x7c\x2d\x2d\x2d\x7c\x2d\x2d\x2d\x7c\x0a\x7c\x20\x60\x6d\x61\x63\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x60\x6d\x61\x63\x6f\x73\x2d\x61\x72\x6d\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x61\x70\x70\x6c\x65\x2d\x64\x61\x72\x77\x69\x6e\x60\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x60\x69\x6f\x73\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x61\x70\x70\x6c\x65\x2d\x69\x6f\x73\x60\x20\x7c\x0a\x7c\x20\x60\x69\x6f\x73\x2d\x73\x69\x6d\x2d\x61\x72\x6d\x36\x34\x60\x20\x7c\x20\x60\x69\x6f\x73\x2d\x73\x69\x6d\x75\x6c\x61\x74\x6f\x72\x2d\x61\x72\x6d\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x61\x70\x70\x6c\x65\x2d\x69\x6f\x73\x2d\x73\x69\x6d\x75\x6c\x61\x74\x6f\x72\x60\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x61\x61\x72\x63\x68\x36\x34\x60\x20\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x61\x72\x6d\x36\x34\x60\x2c\x20\x60\x61\x61\x72\x63\x68\x36\x34\x2d\x75\x6e\x6b\x6e\x6f\x77\x6e\x2d\x6c\x69\x6e\x75\x78\x2d\x67\x6e\x75\x60\x20\x7c\x0a\x7c\x20\x60\x6c\x69\x6e\x75\x78\x2d\x78\x38\x36\x5f\x36\x34\x60\x20\x7c\x20\x60\x78\x38\x36\x5f\x36\x34\x2d\x75\x6e\x6b\x6e\x6f\x77\x6e\x2d\x6c\x69\x6e\x75\x78\x2d\x67\x6e\x75\x60\x20\x7c\x0a\x7c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x7c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x70\x31\x60\x2c\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x75\x6e\x6b\x6e\x6f\x77\x6e\x2d\x77\x61\x73\x69\x60\x2c\x20\x60\x77\x61\x73\x6d\x60\x20\x7c\x0a\x0a\x23\x23\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x20\x70\x61\x72\x74\x69\x61\x6c\x20\x70\x61\x72\x69\x74\x79\x0a\x0a\x54\x68\x65\x20\x60\x77\x61\x73\x6d\x33\x32\x2d\x77\x61\x73\x69\x60\x20\x74\x61\x72\x67\x65\x74\x20\x69\x73\x20\x61\x20\x6e\x6f\x6e\x2d\x6e\x61\x74\x69\x76\x65\x20\x74\x61\x72\x67\x65\x74\x3a\x20\x69\x6e\x73\x74\x65\x61\x64\x20\x6f\x66\x20\x65\x6d\x69\x74\x74\x69\x6e\x67\x20\x6e\x61\x74\x69\x76\x65\x0a\x61\x73\x73\x65\x6d\x62\x6c\x79\x20\x61\x6e\x64\x20\x69\x6e\x76\x6f\x6b\x69\x6e\x67\x20\x74\x68\x65\x20\x73\x79\x73\x74\x65\x6d\x20\x61\x73\x73\x65\x6d\x62\x6c\x65\x72\x20\x61\x6e\x64\x20\x6c\x69\x6e\x6b\x65\x72\x2c\x20\x69\x74\x20\x65\x6d\x69\x74\x73\x20\x61\x20\x57\x65\x62\x41\x73\x73\x65\x6d\x62\x6c\x79\x0a\x6d\x6f\x64\x75\x6c\x65\x20\x28\x60\x2e\x77\x61\x74\x60\x2f\x60\x2e\x77\x61\x73\x6d\x60\x29\x20\x74\x68\x72\x6f\x75\x67\x68\x20\x74\x68\x65\x20\x64\x65\x64\x69\x63\x61\x74\x65\x64\x20\x60\x73\x72\x63\x2f\x63\x6f\x64\x65\x67\x65\x6e\x5f\x77\x61\x73\x6d\x60\x20\x62\x61\x63\x6b\x65\x6e\x64\x2c\x20\x77\x68\x69\x63\x68\x0a\x63\x6f\x6e\x73\x75\x6d\x65\x73\x20\x74\x68\x65\x20\x73\x61\x6d\x65\x20\x45\x49\x52\x20\x74\x68\x65\x20\x6e\x61\x74\x69\x76\x65\x20\x62\x61\x63\x6b\x65\x6e\x64\x73\x20\x75\x73\x65\x2e\x20\x54\x68\x65\x20\x74\x61\x72\x67\x65\x74\x20\x69\x73\x20\x65\x78\x70\x65\x72\x69\x6d\x65\x6e\x74\x61\x6c\x2e\x0a\x50\x72\x6f\x64\x75\x63\x74\x69\x6f\x6e\x20\x61\x72\x74\x69\x66\x61\x63\x74\x20\x67\x65\x6e\x65\x72\x61\x74\x69\x6f\x6e\x20\x70\x65\x72\x66\x6f\x72\x6d\x73\x20\x69\x6e\x2d\x70\x72\x6f\x63\x65\x73\x73\x20\x43\x6f\x72\x65\x20\x76\x61\x6c\x69\x64\x61\x74\x69\x6f\x6e\x20\x77\x69\x74\x68\x0a\x60\x77\x61\x73\x6d\x70\x61\x72\x73\x65\x72\x60\x2e\x20\x54\x68\x65\x20\x64\x65\x64\x69\x63\x61\x74\x65\x64\x20\x68\x6f\x73\x74\x2d\x70\x6f\x72\x74\x61\x62\x69\x6c\x69\x74\x79\x20\x6a\x6f\x62\x20\x69\x73\x20\x67\x72\x65\x65\x6e\x20\x6f\x6e\x20\x45\x6c\x65\x70\x68\x63\x0a\x60\x30\x35\x30\x35\x62\x38\x33\x37\x61\x64\x60\x3b\x20\x69\x74\x20\x63\x68\x65\x63\x6b\x73\x75\x6d\x2d\x70\x69\x6e\x73\x20\x57\x61\x73\x6d\x65\x72\x20\x37\x2e\x32\x2e\x31\x2c\x20\x57\x61\x73\x6d\x74\x69\x6d\x65\x20\x34\x37\x2e\x30\x2e\x32\x2c\x20\x60\x77\x61\x73\x6d\x2d\x74\x6f\x6f\x6c\x73\x60\x0a\x31\x2e\x32\x35\x34\x2e\x30\x2c\x20\x4e\x6f\x64\x65\x20\x32\x36\x2e\x33\x2e\x30\x2c\x20\x61\x6e\x64\x20\x54\x79\x70\x65\x53\x63\x72\x69\x70\x74\x20\x36\x2e\x30\x2e\x33\x2e\x20\x60\x2d\x2d\x65\x6d\x69\x74\x20\x6e\x70\x6d\x60\x20\x70\x61\x63\x6b\x61\x67\x65\x73\x20\x74\x68\x65\x20\x72\x65\x73\x75\x6c\x74\x69\x6e\x67\x0a\x63\x6f\x6d\x6d\x61\x6e\x64\x20\x6d\x6f\x64\x75\x6c\x65\x20\x66\x6f\x72\x20\x4e\x6f\x64\x65\x2e\x6a\x73\x20\x32\x30\x20\x6f\x72\x20\x6e\x65\x77\x65\x72\x2e\x0a\x0a\x55\x6e\x6c\x69\x6b\x65\x20\x74\x68\x65\x20";
echo "wrapped=", (gzuncompress($c) === $want ? "ok" : "MISMATCH"), "\n";
$s = str_repeat("elephc compiles PHP to native code. ", 8);
echo "self-raw=", (gzinflate(gzdeflate($s)) === $s ? "ok" : "MISMATCH"), "\n";
echo "self-wrapped=", (gzuncompress(gzcompress($s)) === $s ? "ok" : "MISMATCH"), "\n";
$t = str_repeat("The quick brown fox jumps over the lazy dog. ", 12)
   . str_repeat("0123456789", 30)
   . "a nearly-unique tail that no earlier window contains: xyzzy plugh frobnicate";
echo "self-varied=", (gzinflate(gzdeflate($t)) === $t ? "ok" : "MISMATCH"), "\n";
echo "self-varied-wrapped=", (gzuncompress(gzcompress($t)) === $t ? "ok" : "MISMATCH"), "\n";
echo "self-empty=", (gzinflate(gzdeflate("")) === "" ? "ok" : "MISMATCH"), "\n";
echo "self-one=", (gzinflate(gzdeflate("x")) === "x" ? "ok" : "MISMATCH"), "\n";
"#;

/// Compiles `source` for `wasm32-wasi`, runs it under Node and answers `(stdout, pages grown)`.
///
/// `pages grown` is the module's final memory minus its declared initial memory, the same
/// measure the leak tests use: a balanced loop grows by one or two pages at most.
fn wasm_audit_run(dir: &std::path::Path, name: &str, source: &str) -> (String, i64) {
    wasm_audit_run_with_preopen(dir, name, source, false)
}

/// Compiles `source` for `wasm32-wasi`, runs it under Node and answers `(stdout, stderr, exit
/// code)` without requiring success, for programs that are EXPECTED to stop on a named fatal.
fn wasm_audit_run_to_fatal(
    dir: &std::path::Path,
    name: &str,
    source: &str,
) -> (String, String, Option<i32>) {
    let runner = dir.join("run_fatal.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let path = dir.join(name);
    fs::write(&path, source).unwrap();
    let built = elephc_cli_command(dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&path)
        .output()
        .expect("failed to invoke elephc");
    assert!(
        built.status.success(),
        "{name} failed to compile: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let stem = name.trim_end_matches(".php");
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join(format!("{stem}.wasm")))
        .current_dir(dir)
        .output()
        .expect("failed to run under Node");
    (
        String::from_utf8_lossy(&run.stdout).to_string(),
        String::from_utf8_lossy(&run.stderr).to_string(),
        run.status.code(),
    )
}

/// `wasm_audit_run` with the test directory preopened as `.` when `preopen` is set, so the
/// program can open real files and directories (and its page growth can be measured doing so).
fn wasm_audit_run_with_preopen(
    dir: &std::path::Path,
    name: &str,
    source: &str,
    preopen: bool,
) -> (String, i64) {
    let runner = dir.join("run_audit.mjs");
    let preopens = if preopen { r#", preopens: { ".": "." }"# } else { "" };
    fs::write(
        &runner,
        format!(
            r#"import {{ readFileSync }} from "node:fs";
import {{ WASI }} from "node:wasi";
const wasi = new WASI({{ version: "preview1", args: ["m"], env: {{}}, returnOnExit: true{preopens} }});
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
const code = wasi.start(instance);
console.error(`pages=${{instance.exports.memory.buffer.byteLength / 65536}}`);
process.exitCode = code;
"#
        ),
    )
    .unwrap();
    let path = dir.join(name);
    fs::write(&path, source).unwrap();
    for extra in [Some("--emit-asm"), None] {
        let mut command = elephc_cli_command(dir);
        command.arg("--target").arg("wasm32-wasi");
        if let Some(flag) = extra {
            command.arg(flag);
        }
        let built = command.arg(&path).output().expect("failed to invoke elephc");
        assert!(
            built.status.success(),
            "{name} failed to compile: {}",
            String::from_utf8_lossy(&built.stderr)
        );
    }
    let stem = name.trim_end_matches(".php");
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join(format!("{stem}.wasm")))
        .current_dir(dir)
        .output()
        .expect("failed to run under Node");
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(run.status.success(), "{name} trapped or exited non-zero: {stderr}");
    let final_pages: i64 = stderr
        .split("pages=")
        .nth(1)
        .and_then(|rest| rest.trim().parse().ok())
        .unwrap_or_else(|| panic!("{name}: the runner reported no page count: {stderr}"));
    let wat = fs::read_to_string(dir.join(format!("{stem}.wat"))).expect("the WAT was written");
    let initial_pages: i64 = wat
        .split("(memory (export \"memory\") ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or_else(|| panic!("{name}: the module declares no initial memory"));
    (
        String::from_utf8_lossy(&run.stdout).to_string(),
        final_pages - initial_pages,
    )
}

/// The opcode, storage-type and terminator spellings found in the program's own EIR functions.
fn wasm_inventory_eir_tokens(
    dir: &std::path::Path,
    name: &str,
    source: &str,
) -> std::collections::BTreeSet<String> {
    let path = dir.join(name);
    fs::write(&path, source).unwrap();
    let out = elephc_cli_command(dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg("--emit-ir")
        // The inventory asks which opcodes the lowering emits, so it reads the unoptimized EIR.
        .arg("--ir-opt=off")
        .arg(&path)
        .output()
        .expect("failed to invoke elephc --emit-ir");
    assert!(
        out.status.success(),
        "{name}: --emit-ir failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut tokens = std::collections::BTreeSet::new();
    // Everything before the first function is the data table; skip it.
    let mut skipping = true;
    for line in text.lines() {
        let trimmed = line.trim();
        if line.starts_with("  function ") {
            skipping = trimmed.starts_with("function _class_propinit_");
            if !skipping {
                if let Some(returned) = trimmed.split(") -> ").nth(1) {
                    if let Some(kind) = returned.split(' ').next() {
                        tokens.insert(kind.to_string());
                    }
                }
            }
            continue;
        }
        if skipping || trimmed.is_empty() || trimmed.ends_with(':') || trimmed == "}" {
            continue;
        }
        let body = trimmed.split(" ; ").next().unwrap_or(trimmed);
        let is_value = body.starts_with('v')
            && body[1..].chars().take_while(char::is_ascii_digit).count() > 0
            && body[1..].trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(": ");
        if is_value {
            let after_colon = body.split(": ").nth(1).unwrap_or("");
            if let Some(kind) = after_colon.split(' ').next() {
                tokens.insert(kind.to_string());
            }
            if let Some(rest) = body.split(" = ").nth(1) {
                if let Some(op) = rest.split(' ').next() {
                    tokens.insert(op.to_string());
                }
            }
        } else if let Some(op) = body.split(' ').next() {
            tokens.insert(op.to_string());
        }
    }
    tokens
}

/// Runs a diagnostic-free probe and checks its stdout against both the pinned php-src text and,
/// when available, a live `php -n`.
fn wasm_inventory_expect_php_output(
    dir: &std::path::Path,
    name: &str,
    source: &str,
    ops: &[Op],
    eir: &[&str],
    expected: &str,
) {
    let (stdout, stderr, code) = wasm_inventory_run(dir, name, source, ops, eir);
    assert_eq!(code, Some(0), "{name}: exited abnormally: {stderr}");
    assert_eq!(stdout, expected, "{name}: differs from php-src");
    assert_eq!(stderr, "", "{name}: php prints nothing on stderr here");
    if let Some(php) = wasm_inventory_php_stdout(dir, name) {
        assert_eq!(stdout, php, "{name}: differs from `php -n`");
    }
}

/// `php -n`'s stdout for the file, or `None` when no `php` binary is installed.
fn wasm_inventory_php_stdout(dir: &std::path::Path, name: &str) -> Option<String> {
    let run = Command::new("php").arg("-n").arg(dir.join(name)).output().ok()?;
    Some(String::from_utf8_lossy(&run.stdout).to_string())
}

/// Asserts the program's EIR holds every `ops` opcode and every `eir` token (a storage type such
/// as `Heap(Hash)` or a terminator such as `fatal`), then compiles and runs it under Node.
/// Answers `(stdout, stderr, exit status)`.
fn wasm_inventory_run(
    dir: &std::path::Path,
    name: &str,
    source: &str,
    ops: &[Op],
    eir: &[&str],
) -> (String, String, Option<i32>) {
    let tokens = wasm_inventory_eir_tokens(dir, name, source);
    for op in ops {
        assert!(
            tokens.contains(op.name()),
            "{name}: the program's own EIR never emits `{}`",
            op.name()
        );
    }
    for token in eir {
        assert!(
            tokens.contains(*token),
            "{name}: the program's own EIR never mentions `{token}`"
        );
    }
    wasm_audit_run_to_fatal(dir, name, source)
}

/// Runs `source` under a live `php -n` when one is installed and answers its stdout, or `None`
/// where there is no php (CI containers have none). The pinned expected text is the assertion;
/// this only cross-checks it when it can.
fn wasm_optional_php_stdout(dir: &std::path::Path, name: &str, source: &str) -> Option<String> {
    let path = dir.join(name);
    fs::write(&path, source).ok()?;
    let out = Command::new("php").arg("-n").arg(&path).current_dir(dir).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// A local rebound to another type clears its old slot instead of leaving a live pointer in it.
///
/// `$q = "a" . $n; $r = $q; $q = 1;` is the shape: `$q`'s slot keeps the STRING storage the
/// frame epilogue walks, and the pointer sitting there is the one `$r` now owns. Leaving it
/// would free a live buffer at the epilogue — measured as four NUL bytes on the native backend
/// before `Op::ZeroLocalSlot` existed, with allocations and frees still balanced because the
/// block freed was a genuinely live one. The loop form repeats it once per iteration.
#[test]
fn test_cli_wasm_abandoned_binding_clears_its_slot() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_abandoned_binding");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ABANDONED_BINDING_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the abandoned-binding probe to WASM");
    assert!(
        output.status.success(),
        "abandoned-binding compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the abandoned-binding probe under Node");
    assert!(
        run.status.success(),
        "the abandoned-binding probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php 8.5.10's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "a7|1\na8|1\nv0:0 v1:1 v2:2 \n",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `class_exists` and its three siblings answer from the module's own declarations.
///
/// `RuntimeFnId::ClassExists`, `RuntimeFnId::InterfaceExists`, `RuntimeFnId::TraitExists` and
/// `RuntimeFnId::EnumExists` are closed-world questions: the checker already requires a literal
/// name in AOT mode, and this module IS the whole program, so each folds to a constant with no
/// runtime table consulted. PHP's `$autoload` argument cannot change that — a name this module
/// never declared has nothing to load.
///
/// The four namespaces are DISTINCT, which is the half worth measuring rather than assuming:
/// php-src 8.5.6 answers `class_exists("Shape")` FALSE for an interface and
/// `interface_exists("Circle")` FALSE for a class. The one crossover is an ENUM —
/// `class_exists("Suit")` is TRUE — because an enum IS a class in PHP.
#[test]
fn test_cli_wasm_answers_the_exists_family_from_its_own_declarations() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_exists_family");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
interface Shape {}
trait Greets {}
enum Suit: string { case Hearts = "H"; }
class Circle implements Shape { use Greets; }

function yn(bool $b): string { return $b ? "T" : "F"; }
echo yn(class_exists("Circle")), yn(class_exists("Nope")), "\n";
echo yn(interface_exists("Shape")), yn(interface_exists("Nope")), "\n";
echo yn(trait_exists("Greets")), yn(trait_exists("Nope")), "\n";
echo yn(enum_exists("Suit")), yn(enum_exists("Nope")), "\n";
echo yn(class_exists("Shape")), yn(interface_exists("Circle")), yn(class_exists("Suit")), "\n";
echo yn(class_exists("circle")), yn(class_exists("\Circle")), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the exists-family probe to WASM");
    assert!(
        output.status.success(),
        "exists-family compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the exists-family probe under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "TF\nTF\nTF\nTF\nFFT\nTT\n",
        "php-src 8.5.6's own answers ({})",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Promoting a list to a hash, appending to a hash, silent hash reads, and `foreach` over both
/// containers match php-src.
///
/// Reaches `array_to_hash`, `hash_append`, `hash_get_silent`, `release_local_slot`, and the
/// `Heap(Array)`, `Heap(Hash)`, `Heap(Iterable)` and `TaggedScalar` storage types.
#[test]
fn test_cli_wasm_array_and_hash_storage_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_containers");
    wasm_inventory_expect_php_output(
        &dir,
        "containers.php",
        r#"<?php
$k = $argc;
$a = [1,2,3]; $h = ["a"=>1,"b"=>2];
$h[] = 5;
$a["x"] = 9;
foreach ($a as $v) { echo $v; }
foreach ($h as $kk => $v) { echo $kk, $v; }
echo $a[10] ?? "dflt", $h["zz"] ?? "dflt2", "\n";
$m = $k > 3 ? [1] : "str";
echo gettype($m), "\n";
"#,
        &[
            Op::ArrayToHash,
            Op::HashAppend,
            Op::HashGetSilent,
            Op::ReleaseLocalSlot,
        ],
        &["Heap(Array)", "Heap(Hash)", "Heap(Iterable)", "TaggedScalar"],
        "1239a1b205dfltdflt2\nstring\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `array_map` with a closure, and the boxed result read back by `implode` and `count`.
#[test]
fn test_cli_wasm_array_map_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_array_map");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ARRAY_MAP_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the array-map probe");
    assert!(
        output.status.success(),
        "array-map compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the array-map probe under Node");
    assert!(
        run.status.success(),
        "array-map probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), ARRAY_MAP_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `array_merge` over lists, and that both operands survive it intact.
///
/// Unlike `+`, which keeps the left's keys and takes only the right's surplus tail, `array_merge`
/// APPENDS every element of the right and reindexes. The two share their element-copy walk, and
/// that walk is where ownership can go wrong in the direction that double-frees rather than leaks:
/// a string element is re-persisted so the result owns its own copy, and a refcounted child is
/// increfed.
///
/// Mixed elements are in here because they live in 16-BYTE slots: reading them at the scalar
/// stride and appending them as scalars wrote into the middle of the previous slot, which showed
/// up as `[1, "x", 2.5]` merging to `1,x,,,` — a corrupted element the source arrays still held
/// correctly.
#[test]
fn test_cli_wasm_array_merge_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_array_merge");
    let php_path = dir.join("main.php");
    fs::write(&php_path, MERGE_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the array_merge probe");
    assert!(
        output.status.success(),
        "array_merge compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the array_merge probe under Node");
    assert!(
        run.status.success(),
        "array_merge probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), MERGE_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// The callback-free array-parity builtins match php over a hash.
///
/// Each of these is a shape of the same insertion-order walk, and each of them answers something
/// other than what its name suggests: `array_is_list` reads the ORDER rather than the key set,
/// the two edges answer `null` rather than `false` for an empty array, `array_replace` keeps the
/// LEFT operand's order, and the two `_assoc` operations compare their values AS STRINGS.
#[test]
fn test_cli_wasm_array_parity_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_array_parity");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ARRAY_PARITY_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the array-parity builtins to WASM");
    assert!(
        output.status.success(),
        "array-parity compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the array-parity builtins under Node");
    assert!(
        run.status.success(),
        "array-parity builtins trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php 8.5.10's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "is_list named: no\n",
            "is_list reordered: no\n",
            "first: ada\n",
            "last: grace\n",
            "replace: host=localhost,port=443,tls=1,sni=example.test\n",
            "diff_assoc: b=2,c=0\n",
            "intersect_assoc: a=1\n",
        ),
    );

    let _ = fs::remove_dir_all(&dir);
}

/// The array rebuilds and mutators match php, including a by-reference `array_unshift`.
///
/// `array_splice` is exercised over three element representations, because the operation copies
/// whole SLOTS and a stride mistake shows up only where the slot is wider than an int. The
/// by-reference case is the other half: the prepend relocates the array, and the caller's
/// variable has to see the moved one.
#[test]
fn test_cli_wasm_array_rebuilds_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_array_rebuild");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ARRAY_REBUILD_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the array rebuilds to WASM");
    assert!(
        output.status.success(),
        "array-rebuild compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the array rebuilds under Node");
    assert!(
        run.status.success(),
        "array rebuilds trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "pad: 1 2 9 9 9 \n",
            "pad left: 9 9 9 1 2 \n",
            "unique: 1 2 3 4 \n",
            "column: Ada Linus \n",
            "reverse: c b a \n",
            "splice ints: 10 21 22 23 40 50 (removed 2)\n",
            "splice words: alpha, BETA, delta (removed beta, gamma)\n",
            "unshifted: 1,2,100,200\n",
        ),
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `array_search`, which shares its scan with `in_array` and boxes the result.
///
/// One scan serves both: it answers the first matching INDEX, which `in_array` reduces to a bool
/// and this boxes. `int|false` travels as a Mixed cell — tag 0 carrying the key, tag 3 carrying
/// false — the same convention `strpos` uses for the same result type, which is why a miss prints
/// as the empty string here.
///
/// Only the LOOSE form exists: the front-end rejects a third operand with "array_search() takes
/// exactly 2 arguments". So the numeric-string rule applies throughout —
/// `array_search("1e1", ["a","10","b"])` is 1, and `array_search(" 10", ...)` matches through the
/// leading whitespace.
#[test]
fn test_cli_wasm_array_search_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_array_search");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ARRAY_SEARCH_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the array_search probe");
    assert!(
        output.status.success(),
        "array_search compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the array_search probe under Node");
    assert!(
        run.status.success(),
        "array_search probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), ARRAY_SEARCH_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `array_slice` over a list, whose offset/length rules are `substr`'s exactly.
///
/// Validated as a MODEL first: a transcription of `substr`'s clamping was checked against php-src
/// on 52 offset/length pairs before any WAT was written, and matched all 52. A negative offset
/// counts from the end and floors at 0, an offset at or past the end gives an empty result, a
/// negative length drops that many from the end, and a length is clamped so the window never runs
/// past the end or backwards.
///
/// `PHP_INT_MIN` is in here because both bounds have to be clamped into `[-n, n]` BEFORE any
/// arithmetic — negating `PHP_INT_MIN` wraps an i64, and the clamp is what makes the rest safe.
#[test]
fn test_cli_wasm_array_slice_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_array_slice");
    let php_path = dir.join("main.php");
    fs::write(&php_path, PHP_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the array_slice probe");
    assert!(
        output.status.success(),
        "array_slice compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the array_slice probe under Node");
    assert!(
        run.status.success(),
        "array_slice probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), PHP_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Widening an `array<int>` that receives a string builds the boxed-element copy php-src's
/// untyped array has all along.
///
/// Reaches `array_to_mixed`: `$ints[] = "s"` is the PHP construct that emits it.
#[test]
fn test_cli_wasm_array_widening_matches_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_array_to_mixed");
    wasm_inventory_expect_php_output(
        &dir,
        "widen.php",
        "<?php\n$ints = [1, 2, 3];\n$ints[] = \"s\";\necho count($ints), \"|\", implode(\",\", $ints), \"\\n\";\n",
        &[Op::ArrayToMixed],
        &[],
        "4|1,2,3,s\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `foreach ($h as $k => $v)` over Mixed hash values, plus `isset($h[$k])` and
/// `array_key_exists($k, $h)` — the pair PHP answers DIFFERENTLY for a stored null.
#[test]
fn test_cli_wasm_assoc_foreach_and_key_tests_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_assoc_keys");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ASSOC_KEYS_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the associative-key probe");
    assert!(
        output.status.success(),
        "associative-key compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the associative-key probe under Node");
    assert!(
        run.status.success(),
        "associative-key probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), ASSOC_KEYS_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies base64 and url coding reproduce php-src, tolerant decoding included.
///
/// The samples pin what separates these from a textbook implementation. `urlencode` folds a
/// space to `+` and percent-encodes `~`, while `rawurlencode` does the opposite on both;
/// percent-encoding is UPPERCASE hex. Decoding never fails: `"a%2"` and `"a%zz"` keep a literal
/// `%`. One-argument `base64_decode` is non-strict, so `"YWJj="`, `"YW Jj"` and `"YWJj\n"` all
/// give `abc`, `"YWJ"` gives `ab`, and `"!!!!"` gives the empty string. Every result goes through
/// `bin2hex` where its bytes are not already printable ASCII.
#[test]
fn test_cli_wasm_base64_and_url_coding_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_codecs");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function t(string $s): void {
    echo bin2hex($s), "|", urlencode($s), "|", rawurlencode($s), "|",
         bin2hex(urldecode($s)), "|", bin2hex(rawurldecode($s)), "|",
         base64_encode($s), "|", bin2hex(base64_decode($s)), "\n";
}
t("");
t("a");
t("ab");
t("abc");
t("abcd");
t("a b+c~d.e_f-g");
t("h\xc3\xa9llo");
t("\x00\x01\xff");
t("a%2");
t("a%zz");
t("%C3%A9");
t("YWJj");
t("YWJj=");
t("YW Jj");
t("YWJ");
t("!!!!");
t("Hello, World!");
t("\n\r\t");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the codecs to WASM");
    assert!(
        output.status.success(),
        "codec compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the codecs under Node");
    assert!(
        run.status.success(),
        "codecs trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "||||||\n",
            "61|a|a|61|61|YQ==|\n",
            "6162|ab|ab|6162|6162|YWI=|69\n",
            "616263|abc|abc|616263|616263|YWJj|69b7\n",
            "61626364|abcd|abcd|61626364|61626364|YWJjZA==|69b71d\n",
            "6120622b637e642e655f662d67|a+b%2Bc%7Ed.e_f-g|a%20b%2Bc~d.e_f-g|61206220637e642e655f662d67|6120622b637e642e655f662d67|YSBiK2N+ZC5lX2YtZw==|69bf9c75e7e0\n",
            "68c3a96c6c6f|h%C3%A9llo|h%C3%A9llo|68c3a96c6c6f|68c3a96c6c6f|aMOpbGxv|865968\n",
            "0001ff|%00%01%FF|%00%01%FF|0001ff|0001ff|AAH/|\n",
            "612532|a%252|a%252|612532|612532|YSUy|6b\n",
            "61257a7a|a%25zz|a%25zz|61257a7a|61257a7a|YSV6eg==|6b3c\n",
            "254333254139|%25C3%25A9|%25C3%25A9|c3a9|c3a9|JUMzJUE5|0b703d\n",
            "59574a6a|YWJj|YWJj|59574a6a|59574a6a|WVdKag==|616263\n",
            "59574a6a3d|YWJj%3D|YWJj%3D|59574a6a3d|59574a6a3d|WVdKaj0=|616263\n",
            "5957204a6a|YW+Jj|YW%20Jj|5957204a6a|5957204a6a|WVcgSmo=|616263\n",
            "59574a|YWJ|YWJ|59574a|59574a|WVdK|6162\n",
            "21212121|%21%21%21%21|%21%21%21%21|21212121|21212121|ISEhIQ==|\n",
            "48656c6c6f2c20576f726c6421|Hello%2C+World%21|Hello%2C%20World%21|48656c6c6f2c20576f726c6421|48656c6c6f2c20576f726c6421|SGVsbG8sIFdvcmxkIQ==|1de965a16a2b95\n",
            "0a0d09|%0A%0D%09|%0A%0D%09|0a0d09|0a0d09|Cg0J|\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `unset($a[$k])` on a loop array whose shapes join into a boxed `array` removes inside the
/// cell (`offset_unset`): string and integer-like string keys, a missing key, and a copy taken
/// before the removals that keeps its own entries. A list the loop turns into a hash is
/// converted once at the loop entry and read back as a hash from the slot `$l = []` declared.
#[test]
fn test_cli_wasm_boxed_array_unset_and_loop_entry_hash_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_boxed_array_unset");
    let source = r#"<?php
function show(array $a): void { foreach ($a as $k => $v) { echo $k, "=", $v, " "; } echo count($a), "\n"; }
$h = [];
for ($i = 0; $i < 6; $i++) {
    if ($i % 3 == 0) { $h["k$i"] = $i; } elseif ($i % 3 == 1) { $h[] = "s$i"; } else { unset($h["k" . ($i - 2)]); }
}
show($h);
$copy = $h;
for ($i = 0; $i < 3; $i++) { if ($i == 1) { unset($h[0]); unset($h["1"]); unset($h["nope"]); } else { $h[] = $i; } }
show($h); show($copy);
$l = [];
for ($i = 0; $i < 4; $i++) { if ($i < 3) { $l[] = $i * 10; } else { unset($l[1]); } }
$l[] = 99;
foreach ($l as $k => $v) { echo $k, "=", $v, " "; }
echo "\n";
"#;
    let expected = "0=s1 1=s4 2\n2=0 3=2 2\n0=s1 1=s4 2\n0=0 2=20 3=99 \n";
    let (stdout, _) = wasm_audit_run(&dir, "boxed_array_unset.php", source);
    assert_eq!(stdout, expected);
    if let Some(php) = wasm_optional_php_stdout(&dir, "boxed_array_unset_php.php", source) {
        assert_eq!(php, expected, "php disagrees with the literal");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A builtin call whose argument an owner slot holds runs, and frees that argument, on WASM.
///
/// Every by-value container argument to a builtin is published in a frame slot bracketed by
/// `push_call_operand_owner` / `pop_call_operand_owner`, so a throw inside the call can retire
/// it. The pair is unwind bookkeeping only: the slot is retired on the normal path by its own
/// `release_local_slot`. The loop repeats each call so a slot left unreleased would show.
#[test]
fn test_cli_wasm_builtin_call_with_an_owned_argument_runs() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_call_operand_owner");
    let php_path = dir.join("main.php");
    fs::write(&php_path, CALL_OPERAND_OWNER_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the call-operand owner probe to WASM");
    assert!(
        output.status.success(),
        "call-operand owner compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the call-operand owner probe under Node");
    assert!(
        run.status.success(),
        "the call-operand owner probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php 8.5's own output for the same file.
    assert_eq!(String::from_utf8_lossy(&run.stdout), "6\n3\n450 100\n");

    let _ = fs::remove_dir_all(&dir);
}

/// A closure capturing by value, and `call_user_func` over closures and over `[$object, "m"]` /
/// `["Class", "m"]` callables, match php-src.
///
/// Reaches `closure_capture` and `callable_descriptor_invoke`.
#[test]
fn test_cli_wasm_captured_closures_and_descriptor_calls_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_callables");
    wasm_inventory_expect_php_output(
        &dir,
        "callables.php",
        r#"<?php
class Commands {
    public function greet(string $who): string { return "Hello, " . $who; }
    public static function help(): string { return "help"; }
}
$h = new Commands();
echo call_user_func([$h, "greet"], "world"), "\n";
echo call_user_func(["Commands", "help"]), "\n";
$n = $argc;
$f = function () use ($n) { return $n + 41; };
echo call_user_func($f), "\n";
"#,
        &[Op::ClosureCapture, Op::CallableDescriptorInvoke],
        &[],
        "Hello, world\nhelp\n42\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `chr` and `ord` reproduce php-src, including the values PHP does not reject.
///
/// PHP does not refuse an out-of-range `chr`: it constrains the argument with `% 256`, bringing a
/// negative remainder back up, so `chr(-1)` is `\xff` and `chr(1000000)` is `\x40`. `ord` answers
/// 0 for the empty string and the FIRST byte of a longer one. Since PHP 8.5 both cases are
/// deprecated, but they still answer, and the value is what this compares.
///
/// Each helper is reached through a user function returning a `string`, which is what makes this
/// also the coverage for `Op::StrPersist`: without it the returned bytes would not outlive the
/// callee's frame.
#[test]
fn test_cli_wasm_chr_and_ord_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_chr_ord");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function c(int $n): string { return chr($n); }
function o(string $s): int { return ord($s); }
echo bin2hex(c(65)), "|", bin2hex(c(0)), "|", bin2hex(c(255)), "|", bin2hex(c(10)), "\n";
echo bin2hex(c(-1)), "|", bin2hex(c(-256)), "|", bin2hex(c(-257)), "|", bin2hex(c(256)), "|", bin2hex(c(257)), "|", bin2hex(c(1000000)), "\n";
echo o("A"), "|", o("\xff"), "|", o("0"), "|", o(""), "|", o("AB"), "\n";
echo bin2hex(c(o("Z"))), "|", o(c(200)), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile chr/ord to WASM");
    assert!(
        output.status.success(),
        "chr/ord compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run chr/ord under Node");
    assert!(
        run.status.success(),
        "chr/ord trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "41|00|ff|0a\n",
            "ff|00|ff|00|01|40\n",
            "65|255|48|0|65\n",
            "5a|200\n",
        )
    );

    // php-src 8.5 diagnoses the six out-of-range `chr` arguments and the two `ord` arguments
    // that are not one byte, once each — counted rather than matched whole, because php-src also
    // prints a file, line and stack trace this target does not reproduce.
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(stderr.matches("chr():").count(), 6, "stderr was: {stderr}");
    assert_eq!(stderr.matches("ord():").count(), 2, "stderr was: {stderr}");

    let _ = fs::remove_dir_all(&dir);
}

/// The `ctype_*` family classifies every byte of a string the way php-src does under the
/// C locale, which is the locale a WASI module answers with: it links no libc and follows no
/// process locale, so the classifier carries the C tables (`__rt_ctype_string`).
///
/// The battery stays in ASCII, where the C and UTF-8 locales agree, so the `php -n`
/// cross-check holds on any host; the high-byte divergence from a UTF-8 locale is the
/// documented locale choice, not a misclassification. An integer or `mixed` argument is
/// refused at compile time (php-src's deprecated integer fallback is not reproduced), which
/// `codegen_wasm::builtins::tests::ctype_admits_only_the_string_form` pins.
#[test]
fn test_cli_wasm_ctype_family_matches_php_c_locale() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_ctype");
    wasm_inventory_expect_php_output(
        &dir,
        "ctype.php",
        r#"<?php
$cases = ["123", "12a", "", " 12", "abc", "ABC", "a1", " \t\n", "\x7f", "~_", "1aF", "g", "09AZaz", "\x00\x1f", " \x0b\x0c\r", "Az09", "~", " "];
foreach ($cases as $c) {
  $line = bin2hex($c);
  $line .= "|" . (ctype_alnum($c) ? "1" : "0");
  $line .= "|" . (ctype_alpha($c) ? "1" : "0");
  $line .= "|" . (ctype_cntrl($c) ? "1" : "0");
  $line .= "|" . (ctype_digit($c) ? "1" : "0");
  $line .= "|" . (ctype_graph($c) ? "1" : "0");
  $line .= "|" . (ctype_lower($c) ? "1" : "0");
  $line .= "|" . (ctype_print($c) ? "1" : "0");
  $line .= "|" . (ctype_punct($c) ? "1" : "0");
  $line .= "|" . (ctype_space($c) ? "1" : "0");
  $line .= "|" . (ctype_upper($c) ? "1" : "0");
  $line .= "|" . (ctype_xdigit($c) ? "1" : "0");
  echo $line, "\n";
}
"#,
        &[Op::RuntimeCall],
        // The EIR token extractor keeps each value line's storage kind and op name, so the
        // ctype calls show up as `runtime_call`; which runtime function each one names is
        // proven by the output match below, not by a token.
        &["runtime_call"],
        concat!(
            "313233|1|0|0|1|1|0|1|0|0|0|1\n",
            "313261|1|0|0|0|1|0|1|0|0|0|1\n",
            "|0|0|0|0|0|0|0|0|0|0|0\n",
            "203132|0|0|0|0|0|0|1|0|0|0|0\n",
            "616263|1|1|0|0|1|1|1|0|0|0|1\n",
            "414243|1|1|0|0|1|0|1|0|0|1|1\n",
            "6131|1|0|0|0|1|0|1|0|0|0|1\n",
            "20090a|0|0|0|0|0|0|0|0|1|0|0\n",
            "7f|0|0|1|0|0|0|0|0|0|0|0\n",
            "7e5f|0|0|0|0|1|0|1|1|0|0|0\n",
            "316146|1|0|0|0|1|0|1|0|0|0|1\n",
            "67|1|1|0|0|1|1|1|0|0|0|0\n",
            "3039415a617a|1|0|0|0|1|0|1|0|0|0|0\n",
            "001f|0|0|1|0|0|0|0|0|0|0|0\n",
            "200b0c0d|0|0|0|0|0|0|0|0|1|0|0\n",
            "417a3039|1|0|0|0|1|0|1|0|0|0|0\n",
            "7e|0|0|0|0|1|0|1|1|0|0|0\n",
            "20|0|0|0|0|0|0|1|0|1|0|0\n",
        ),
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Widening a nested `array<array<int>>` into `array<mixed>` boxes each inner array into its
/// own cell, at both boundaries that widen: the `array_to_mixed` op an assignment emits (forced
/// here by appending a string, which only an `array<mixed>` slot can hold) and the call-argument
/// conversion a `array<mixed>` parameter asks for.
///
/// Each boxed cell shares the inner array copy-on-write (`__rt_mixed_from_value` increfs the
/// container tags), so counting rows through the widened copy proves the elements survive the
/// conversion as arrays rather than as raw pointers read back as cells.
#[test]
fn test_cli_wasm_nested_array_widening_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_nested_widen");
    wasm_inventory_expect_php_output(
        &dir,
        "widen.php",
        r#"<?php
function rows(array $a): int {
  $n = 0;
  foreach ($a as $row) { $n += is_array($row) ? count($row) : 0; }
  return $n;
}
$outer = [[10, 20], [30, 40]];
echo rows($outer), "\n";
$copy = $outer;
$copy[] = "tail";
echo rows($copy), "\n";
echo count($copy), "\n";
"#,
        &[Op::ArrayToMixed],
        &["array_to_mixed"],
        "4\n4\n3\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `is_subclass_of` and the string-subject form of `is_a` answer from the module's own class
/// hierarchy, the way `class_exists` answers from its declarations: literal names in, a
/// constant bool out.
///
/// The matrix pins php's semantics at every edge, each measured against php-src 8.5 before
/// being written down: a class is not a subclass of itself, inheritance runs both through
/// parents and through interfaces (transitively — `C implements J`, `J extends I` answers
/// true for `I`), interface-against-interface extension, unknown names and traits answer
/// false, names fold case-insensitively with a leading backslash stripped, `$allow_string`
/// defaults differ between the two builtins (`is_subclass_of` accepts string subjects unless
/// told otherwise, `is_a` refuses them silently), an object subject ignores the flag, and
/// `is_a` — unlike `is_subclass_of` — answers true for the same DECLARED name on both sides,
/// trait included (`is_a('T', 'T', true)` with a declared trait `T`), while two unresolvable
/// names never answer true even when spelled identically. Computed names are refused at
/// compile time rather than guessed at.
#[test]
fn test_cli_wasm_class_name_relations_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_class_relations_bool");
    wasm_inventory_expect_php_output(
        &dir,
        "relations.php",
        r#"<?php
interface I {} interface J extends I {} class Base {} class Specialized extends Base {}
class C implements J {} class D extends Specialized {} trait T {}
function b(bool $v): string { return $v ? "1" : "0"; }
$o = new C();
echo b(is_subclass_of("Specialized", "Base")), b(is_subclass_of("Base", "Base")), b(is_subclass_of("Base", "Specialized")), "\n";
echo b(is_subclass_of("D", "Base")), b(is_subclass_of("C", "I")), b(is_subclass_of("J", "I")), b(is_subclass_of("I", "J")), "\n";
echo b(is_subclass_of("Nope", "Base")), b(is_subclass_of("Base", "Nope")), b(is_subclass_of("C", "T")), b(is_subclass_of("T", "Base")), "\n";
echo b(is_subclass_of("specialized", "base")), b(is_subclass_of("\\Specialized", "\\Base")), "\n";
echo b(is_subclass_of("C", "I", false)), b(is_subclass_of($o, "I")), b(is_subclass_of($o, "I", false)), "\n";
echo b(is_a("Base", "Base", true)), b(is_a("Specialized", "Base", true)), b(is_a("Specialized", "Base")), b(is_a("Base", "Specialized", true)), "\n";
echo b(is_a("C", "I", true)), b(is_a("I", "I", true)), b(is_a("Nope", "Base", true)), b(is_a("D", "D", true)), "\n";
echo b(is_a($o, "I")), b(is_a($o, "Base")), "\n";
echo b(is_a("T", "T", true)), b(is_a("T", "T")), b(is_a("T", "Base", true)), b(is_subclass_of("T", "T")), "\n";
echo b(is_a("t", "T", true)), b(is_a("\\T", "T", true)), "\n";
"#,
        &[Op::RuntimeCall],
        &["runtime_call", "const_bool"],
        concat!(
            "100\n",
            "1110\n",
            "0000\n",
            "11\n",
            "011\n",
            "1100\n",
            "1101\n",
            "10\n",
            "1000\n",
            "11\n",
        ),
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A bool reaching an int context — the explicit `(int) $bool`, the implicit coercion at an
/// int parameter, an int return, or an int-typed local — is php's exact widening: true
/// answers 1 and false answers 0, silently, and a bool already rides the same i64 word as
/// 0/1, so both the cast gate and the value-transfer gate admit it as the identity. The
/// battery drives the bool from runtime comparisons and literals so no constant folding can
/// hide the transfer, and pins php-src's own answers for every shape.
#[test]
fn test_cli_wasm_bool_to_int_widening_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_bool_int");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function takes_int(int $n): int { return $n; }
function gives_int(): int { $b = 1 === 2; return $b; }
$b = 1 === 1;
$f = 1 === 2;
echo (int)$b, "|", (int)$f, "\n";
echo takes_int($b), "|", takes_int($f), "\n";
echo takes_int(true), "|", takes_int(false), "\n";
$g = strlen("abc") > 2;
echo (int)$g, "|", takes_int($g), "\n";
$h = false;
echo (int)$h, "|", takes_int($h), "\n";
echo gives_int(), "\n";
$i = takes_int($b);
echo $i, "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the bool-to-int battery to WASM");
    assert!(
        output.status.success(),
        "bool-to-int compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the bool-to-int battery under Node");
    assert!(
        run.status.success(),
        "bool-to-int battery trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "1|0\n",
            "1|0\n",
            "1|0\n",
            "1|1\n",
            "0|0\n",
            "0\n",
            "1\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `printf` coerces its arguments the way php-src 8.5 measures it, silently: a boxed Mixed
/// cell riding `%s` goes through the same per-tag (string) cast the explicit cast uses
/// (int decimal, float text, bool "1"/"", null "", array "Array" with its warning), a bool
/// answers 1/0 for the integer conversions on the word it already rides, and an int widens
/// to a float for `%f`. The Mixed arguments arrive through an opaque `mixed` parameter so
/// the call site cannot see the static type. The array case's warning is counted on stderr
/// rather than matched whole: php-src prints it on stdout with a file and line this target
/// deliberately does not reproduce.
#[test]
fn test_cli_wasm_printf_argument_coercions_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_printf_coerce");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function ident(mixed $v): mixed { return $v; }
printf("[%s]\n", ident("hello"));
printf("[%s]\n", ident(42));
printf("[%s]\n", ident(1.5));
printf("[%s][%s]\n", ident(true), ident(false));
printf("[%s]\n", ident(null));
printf("[%s]\n", ident([1,2]));
printf("[%d][%d]\n", true, false);
printf("[%x][%o][%b]\n", true, false, true);
printf("[%f][%.2f]\n", 42, 7);
printf("[%-12s|]\n", ident("abc"));
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the printf coercion battery to WASM");
    assert!(
        output.status.success(),
        "printf coercion compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the printf coercion battery under Node");
    assert!(
        run.status.success(),
        "printf coercion battery trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5's own answers, minus the array warning it prints on stdout with a file
    // and line this target does not reproduce.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "[hello]\n",
            "[42]\n",
            "[1.5]\n",
            "[1][]\n",
            "[]\n",
            "[Array]\n",
            "[1][0]\n",
            "[1][0][1]\n",
            "[42.000000][7.00]\n",
            "[abc         |]\n",
        )
    );

    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        stderr.matches("Warning: Array to string conversion").count(),
        1,
        "stderr was: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `json_encode` honors JSON_UNESCAPED_UNICODE (256) and JSON_UNESCAPED_LINE_TERMINATORS
/// (2048) the way php-src 8.5 measures them, and `json_last_error`/`json_last_error_msg`
/// answer the code and wording of the last completed encode. Measured on the oracle:
/// 2048 alone changes nothing; 256 emits the validated UTF-8 bytes raw EXCEPT U+2028/U+2029,
/// which stay `\u2028`/`\u2029` unless 2048 is set too; a completed encode resets the code to
/// 0 ("No error"), so the last completed call wins like php's global. The flags must be
/// provably literal at the call site — a constant expression (`512 - 256`, `256 | 2048`) or a
/// slot holding one (`$flags = 256 | 2048;` then `json_encode($text, $flags)`) is accepted,
/// an opaque parameter is refused, and so is any other bit (128 here) — a half-implementation
/// would be worse than the refusal. The error matrix pins the codes the encoder can raise:
/// INF/NAN answer 7, a pure enum 11, malformed UTF-8 5, each with ext/json's own wording, and
/// a backed enum encodes as its scalar value. The serializer self-return cases pin php's
/// property-walk semantics: `return $this;` walks the public properties (`{"x":1}` for a
/// plain class, `{"name":"Ready"}` for a pure enum, `{"name":"Ready","value":"ready"}` for a
/// backed one — name ahead of value, independently of the slot layout), while a distinct
/// object answer is encoded recursively.
#[test]
fn test_cli_wasm_json_flags_and_last_error_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_json_flags");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
$text = "caf\u{00E9} \u{2028}line\u{2029} \u{1F600} end";

function show(string $label, $v): void {
    $r = json_encode($v);
    if ($r === false) {
        echo $label, ":false:", json_last_error(), ":", json_last_error_msg(), "\n";
    } else {
        echo $label, ":", $r, ":", json_last_error(), ":", json_last_error_msg(), "\n";
    }
}

$r = json_encode($text);
echo "default:", $r === false ? "false" : bin2hex($r), ":", json_last_error(), ":", json_last_error_msg(), "\n";
$r = json_encode($text, 256);
echo "unescaped:", $r === false ? "false" : bin2hex($r), ":", json_last_error(), ":", json_last_error_msg(), "\n";
$r = json_encode($text, 2048);
echo "lineterms:", $r === false ? "false" : bin2hex($r), ":", json_last_error(), ":", json_last_error_msg(), "\n";
$r = json_encode($text, 256 | 2048);
echo "both:", $r === false ? "false" : bin2hex($r), ":", json_last_error(), ":", json_last_error_msg(), "\n";
$r = json_encode($text, 512 - 256);
echo "computed:", $r === false ? "false" : bin2hex($r), ":", json_last_error(), ":", json_last_error_msg(), "\n";
$flags = 256 | 2048;
$r = json_encode($text, $flags);
echo "slottraced:", $r === false ? "false" : bin2hex($r), ":", json_last_error(), ":", json_last_error_msg(), "\n";

show("nan", NAN);
show("inf", INF);
enum Pure { case Ready; }
enum Backed: string { case Pending = 'pending'; }
show("pure_enum", Pure::Ready);
show("backed_enum", Backed::Pending);
show("ok_after_error", "hello");
show("bad_utf8", "\xC3\x28");

class PlainSelf implements JsonSerializable {
    public int $x = 1;
    public function jsonSerialize(): mixed { return $this; }
}
show("plain_self", new PlainSelf());
enum PureSelf implements JsonSerializable {
    case Ready;
    public function jsonSerialize(): mixed { return $this; }
}
show("pure_self", PureSelf::Ready);
enum BackedSelf: string implements JsonSerializable {
    case Ready = "ready";
    public function jsonSerialize(): mixed { return $this; }
}
show("backed_self", BackedSelf::Ready);
class OtherSelf implements JsonSerializable {
    public function jsonSerialize(): mixed { return new PlainOther(); }
}
class PlainOther { public int $z = 2; }
show("other_self", new OtherSelf());
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the json flags battery to WASM");
    assert!(
        output.status.success(),
        "json flags compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the json flags battery under Node");
    assert!(
        run.status.success(),
        "json flags battery trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.10's own answers, byte for byte (bin2hex keeps the raw UTF-8
    // of the unescaped cases comparable without embedding them in this source).
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "default:226361665c7530306539205c75323032386c696e655c7532303239205c75643833645c756465303020656e6422:0:No error\n",
            "unescaped:22636166c3a9205c75323032386c696e655c753230323920f09f988020656e6422:0:No error\n",
            "lineterms:226361665c7530306539205c75323032386c696e655c7532303239205c75643833645c756465303020656e6422:0:No error\n",
            "both:22636166c3a920e280a86c696e65e280a920f09f988020656e6422:0:No error\n",
            "computed:22636166c3a9205c75323032386c696e655c753230323920f09f988020656e6422:0:No error\n",
            "slottraced:22636166c3a920e280a86c696e65e280a920f09f988020656e6422:0:No error\n",
            "nan:false:7:Inf and NaN cannot be JSON encoded\n",
            "inf:false:7:Inf and NaN cannot be JSON encoded\n",
            "pure_enum:false:11:Non-backed enums have no default serialization\n",
            "backed_enum:\"pending\":0:No error\n",
            "ok_after_error:\"hello\":0:No error\n",
            "bad_utf8:false:5:Malformed UTF-8 characters, possibly incorrectly encoded\n",
            "plain_self:{\"x\":1}:0:No error\n",
            "pure_self:{\"name\":\"Ready\"}:0:No error\n",
            "backed_self:{\"name\":\"Ready\",\"value\":\"ready\"}:0:No error\n",
            "other_self:{\"z\":2}:0:No error\n",
        )
    );

    // An unknown flag bit is refused at compile time rather than half-honored.
    let refuse_bit = dir.join("refuse_bit.php");
    fs::write(
        &refuse_bit,
        "<?php\n$text = \"hello\";\necho json_encode($text, 128), \"\\n\";\n",
    )
    .unwrap();
    let refused = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&refuse_bit)
        .output()
        .expect("failed to attempt the unknown-bit compile");
    assert!(
        !refused.status.success(),
        "json_encode with an unknown flag bit (128) must be refused"
    );
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("provably literal int"),
        "refusal should name the flags gate, stderr was: {}",
        String::from_utf8_lossy(&refused.stderr)
    );

    // Flags that are not provably literal at the call site are refused too.
    let refuse_opaque = dir.join("refuse_opaque.php");
    fs::write(
        &refuse_opaque,
        concat!(
            "<?php\n",
            "function encode_with(string $text, int $flags): string {\n",
            "    return json_encode($text, $flags);\n",
            "}\n",
            "echo encode_with(\"hello\", 256), \"\\n\";\n",
        ),
    )
    .unwrap();
    let refused = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&refuse_opaque)
        .output()
        .expect("failed to attempt the opaque-flags compile");
    assert!(
        !refused.status.success(),
        "json_encode with opaque (non-literal) flags must be refused"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// An untyped interface method declares no return type, so the call site asks for a boxed
/// Mixed cell while every concrete implementor answers its own inferred shape. The interface
/// dispatch boxes the body's return into that cell (`box_call_result_into_mixed`, the same
/// helper the mixed/union dynamic path uses), which php-src measures here case by case: a
/// string answer arrives as the string, an int answer as the int, and a void body's call
/// evaluates to null — boxed, so `$x === null` holds. The honesty guards pin the two refusals:
/// implementors answering DIFFERENT php types through one storage word (int vs bool — the
/// boxing tag would be ambiguous) and implementors answering different storages (I64 vs Str —
/// one dispatch stub cannot carry both) are both refused at compile time rather than
/// misboxed.
#[test]
fn test_cli_wasm_interface_method_result_boxing_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_iface_boxing");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
interface Greeter { public function greet(); }
class English implements Greeter { public function greet() { return "hello"; } }
class French implements Greeter { public function greet() { return "bonjour"; } }
function greet_all(Greeter $g) { echo $g->greet(), "\n"; }
greet_all(new English());
greet_all(new French());

interface Runner { public function run(); }
class Task implements Runner { public function run() { echo "ran\n"; } }
function run_it(Runner $r) { $x = $r->run(); echo $x === null ? "null\n" : "not-null\n"; }
run_it(new Task());

interface Counter { public function count(); }
class Tally implements Counter { public function count() { return 42; } }
function count_it(Counter $c) { $n = $c->count(); echo "count=", $n, "\n"; }
count_it(new Tally());
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the interface boxing battery to WASM");
    assert!(
        output.status.success(),
        "interface boxing compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the interface boxing battery under Node");
    assert!(
        run.status.success(),
        "interface boxing battery trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.10's own answers, byte for byte.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!("hello\n", "bonjour\n", "ran\n", "null\n", "count=42\n",)
    );

    // Implementors answering different php types through the same I64 word (int vs bool):
    // the boxing tag would be ambiguous, so the call is refused.
    let refuse_tag = dir.join("refuse_tag.php");
    fs::write(
        &refuse_tag,
        concat!(
            "<?php\n",
            "interface Shape { public function id(); }\n",
            "class A implements Shape { public function id() { return 1; } }\n",
            "class B implements Shape { public function id() { return true; } }\n",
            "function show(Shape $s) { echo $s->id(), \"\\n\"; }\n",
            "show(new A());\nshow(new B());\n",
        ),
    )
    .unwrap();
    let refused = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&refuse_tag)
        .output()
        .expect("failed to attempt the ambiguous-tag compile");
    assert!(
        !refused.status.success(),
        "interface implementors answering int vs bool through one word must be refused"
    );
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("one dispatch stub carries one signature"),
        "refusal should name the shared-signature guard, stderr was: {}",
        String::from_utf8_lossy(&refused.stderr)
    );

    // Implementors answering different storages (I64 vs Str): one stub cannot carry both.
    let refuse_storage = dir.join("refuse_storage.php");
    fs::write(
        &refuse_storage,
        concat!(
            "<?php\n",
            "interface Shape2 { public function name(); }\n",
            "class C implements Shape2 { public function name() { return 42; } }\n",
            "class D implements Shape2 { public function name() { return \"d\"; } }\n",
            "function show2(Shape2 $s) { echo $s->name(), \"\\n\"; }\n",
            "show2(new C());\nshow2(new D());\n",
        ),
    )
    .unwrap();
    let refused = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&refuse_storage)
        .output()
        .expect("failed to attempt the mixed-storage compile");
    assert!(
        !refused.status.success(),
        "interface implementors answering I64 vs Str must be refused"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `phpcredits()` with flags known only at run time prints each credits section through the
/// `EchoIfFlagSet` core operation — the section's text is written when the flag word has a
/// bit of the section's mask set, through the same stdout indirection `echo` uses, so output
/// buffers see it. The flags arrive through an `int` parameter here so the call cannot fold
/// them at compile time and the runtime path is the one pinned. `declare(ticks=N)` counts
/// statements on the program-wide counter (ZEND_TICKS' `++count >= n` reset); with no tick
/// function registered — `register_tick_function` stays refused on this target, pinned
/// below — the counter is unobservable and the braced and alternative declare bodies run
/// exactly like php.
#[test]
fn test_cli_wasm_phpcredits_runtime_flags_and_ticks_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_credits_ticks");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function credits_for(int $flags): void {
    phpcredits($flags);
}
credits_for(CREDITS_GROUP);
echo "---\n";
credits_for(CREDITS_QA);

declare(ticks=2) {
    echo "braced\n";
    echo "body\n";
}
declare(ticks=1):
    echo "alternative\n";
enddeclare;
echo "done\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the credits/ticks battery to WASM");
    assert!(
        output.status.success(),
        "credits/ticks compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the credits/ticks battery under Node");
    assert!(
        run.status.success(),
        "credits/ticks battery trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.10's own answers, byte for byte (the credits text is elephc's own
    // phpcredits_text, identical on every target).
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "PHP Credits\n",
            "\n",
            "PHP Group\n",
            "Thies C. Arntzen, Stig Bakken, Shane Caraveo, Andi Gutmans, Rasmus Lerdorf, Sam Ruby, Sascha Schumann, Zeev Suraski, Jim Winstead, Andrei Zmievski\n",
            "---\n",
            "PHP Credits\n",
            "\n",
            "PHP Quality Assurance Team\n",
            "Ilia Alshanetsky, Joerg Behrens, Antony Dovgal, Stefan Esser, Moriyoshi Koizumi, Magnus Maatta, Sebastian Nohn, Derick Rethans, Melvyn Sopacua, Pierre-Alain Joye, Dmitry Stogov, Felipe Pena, David Soria Parra, Stanislav Malyshev, Julien Pauli, Stephen Zarkos, Anatol Belski, Remi Collet, Ferenc Kovacs\n",
            "braced\n",
            "body\n",
            "alternative\n",
            "done\n",
        )
    );

    // Registering a tick function stays refused: the tick list would need the callable
    // descriptor machinery this target does not lower yet.
    let refuse_tick = dir.join("refuse_tick.php");
    fs::write(
        &refuse_tick,
        concat!(
            "<?php\n",
            "declare(ticks=1) {\n",
            "    register_tick_function(function () { echo \"tick\\n\"; });\n",
            "    echo \"body\\n\";\n",
            "}\n",
        ),
    )
    .unwrap();
    let refused = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&refuse_tick)
        .output()
        .expect("failed to attempt the tick-registration compile");
    assert!(
        !refused.status.success(),
        "register_tick_function must stay refused on wasm32-wasi"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A `scalar_param_guard` that yields the converted scalar (modes `i`/`f`) coerces a boxed
/// Mixed argument the way php-src does, measured case by case on php 8.5: an int and a bool
/// pass to an `int` parameter, an in-range float truncates, a WHOLLY numeric string converts
/// (whitespace around, sign, float-form, i64's exact bounds, an overflowing negative integer
/// text falling back through f64 to INT64_MIN), and a `float` parameter widens ints and bools,
/// keeps floats, and parses wholly numeric strings including overflow to INF. Leading-numeric
/// and non-numeric strings, null, containers and out-of-range or non-finite floats are
/// refused — those paths exit the process, so this matrix sticks to the accepted cases; the
/// refusal and deprecation paths are pinned by the shared coercion helpers' own tests.
///
/// The argument arrives through an opaque `mixed` return so the call site cannot see the
/// static type and the guard is actually emitted.
#[test]
fn test_cli_wasm_numeric_param_guard_coercion_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_numeric_param_guard");
    wasm_inventory_expect_php_output(
        &dir,
        "coerce.php",
        r#"<?php
function id($v) { return $v; }
function fi(int $x): int { return $x; }
function ff(float $x): float { return $x; }
echo fi(id(42)), "\n";
echo fi(id(true)), "\n";
echo fi(id(false)), "\n";
echo fi(id(4.0)), "\n";
echo fi(id(-4.0)), "\n";
echo fi(id("42")), "\n";
echo fi(id(" 42 ")), "\n";
echo fi(id("+7")), "\n";
echo fi(id("-0")), "\n";
echo fi(id("1e3")), "\n";
echo fi(id("9223372036854775807")), "\n";
echo fi(id("-9223372036854775808")), "\n";
echo fi(id("-9223372036854775809")), "\n";
echo fi(id("5.")), "\n";
echo fi(id("5.e3")), "\n";
echo ff(id(42)), "\n";
echo ff(id(true)), "\n";
echo ff(id(false)), "\n";
echo ff(id(4.5)), "\n";
echo ff(id("42")), "\n";
echo ff(id("4.5")), "\n";
echo ff(id(".5")), "\n";
echo ff(id("5.")), "\n";
echo ff(id("5.e3")), "\n";
echo ff(id("1e3")), "\n";
echo ff(id("9999999999999999999999")), "\n";
echo ff(id("1e999")), "\n";
echo ff(id("-1e999")), "\n";
"#,
        &[Op::ScalarParamGuard],
        &["scalar_param_guard"],
        concat!(
            "42\n1\n0\n4\n-4\n42\n42\n7\n0\n1000\n",
            "9223372036854775807\n-9223372036854775808\n-9223372036854775808\n5\n5000\n",
            "42\n1\n0\n4.5\n42\n4.5\n0.5\n5\n5000\n1000\n1.0E+22\nINF\n-INF\n",
        ),
    );
    let _ = fs::remove_dir_all(&dir);
}

/// An object element slot holds a plain pointer, so a subclass (or interface implementor)
/// instance widens into an array whose element type is the parent — the same widening
/// `argument_is_a_descendant_of_the_parameter` already admits at call boundaries, where the
/// callee reads properties through the parent's offsets. The battery pins that the layout
/// compatibility holds on reads too: an abstract parent with hooked properties, an interface
/// element type, and a three-level hierarchy that REDECLARES the property at each level all
/// answer php-src's own bytes.
#[test]
fn test_cli_wasm_object_element_widening_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_object_element");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
interface Named { public function name(): string; }
class Base { public string $tag = "base"; public function name(): string { return $this->tag; } }
class Mid extends Base { public string $tag = "mid"; }
class Leaf extends Mid implements Named { public string $tag = "leaf"; public function name(): string { return "leaf-" . $this->tag; } }
class Other implements Named { public function name(): string { return "other"; } }

$items = [new Leaf(), new Other()];
foreach ($items as $it) {
    echo $it->name(), "\n";
}
$baselist = [new Mid(), new Leaf()];
foreach ($baselist as $b) {
    echo $b->name(), "|", $b->tag, "\n";
}
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the object-element battery to WASM");
    assert!(
        output.status.success(),
        "object-element compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the object-element battery under Node");
    assert!(
        run.status.success(),
        "object-element battery trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!("leaf-leaf\n", "other\n", "mid|mid\n", "leaf-leaf|leaf\n",)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `usleep` and `sleep` block through a real WASI `poll_oneoff` clock subscription
/// (`__rt_sleep_ns`), so the wall-clock output around them matches php's — the durations
/// themselves are wall time, which no byte comparison can assert, only the ordering and the
/// answers (`usleep` null, `sleep` zero seconds remaining).
#[test]
fn test_cli_wasm_sleep_blocks_like_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_sleep");
    wasm_inventory_expect_php_output(
        &dir,
        "sleep.php",
        r#"<?php
echo "start\n";
usleep(100000);
echo "uslept\n";
$s = sleep(1);
echo "slept $s\n";
usleep(0);
echo "done\n";
"#,
        &[Op::RuntimeCall],
        &["runtime_call"],
        "start\nuslept\nslept 0\ndone\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `self::class` / `static::class` resolve per receiver, and call arguments that are owned
/// temporaries are lent to the callee.
///
/// Reaches `const_class_name` and `borrow`.
#[test]
fn test_cli_wasm_class_name_constants_and_lent_arguments_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_class_name");
    wasm_inventory_expect_php_output(
        &dir,
        "class_name.php",
        r#"<?php
class P {
    public function who(): string { return self::class . "/" . static::class; }
}
class Q extends P {}
echo (new P)->who(), "|", (new Q)->who(), "\n";
echo implode(",", [1, 2, 3]), "|", count([4, 5]), "\n";
function pair(array $a, array $b): int { return count($a) + count($b); }
echo pair([1, 2], [3]), "\n";
"#,
        &[Op::ConstClassName, Op::Borrow],
        &[],
        "P/P|P/Q\n1,2,3|2\n3\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `class_implements`/`class_uses`/`class_parents` and `count()` on a Countable match php.
///
/// The three relations fold to a hash at compile time, so what has to be proven is not that a
/// call happens but that the ANSWER agrees with php — including its iteration ORDER, which
/// `foreach` makes observable. `count($cart)` shares the run because it is the other half of
/// the same SPL foundation and reaches the object's own method.
#[test]
fn test_cli_wasm_class_relations_and_countable_count_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_class_relations");
    let php_path = dir.join("main.php");
    fs::write(&php_path, CLASS_RELATIONS_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the class relations to WASM");
    assert!(
        output.status.success(),
        "class-relation compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the class relations under Node");
    assert!(
        run.status.success(),
        "class relations trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "items: 2\nCart interfaces:\n- Countable => Countable\nCart traits:\n- Auditable => Auditable\nStale parents:\n- RuntimeException => RuntimeException\n- Exception => Exception\n",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `clone $obj`, across every property kind the copy has to treat differently.
///
/// Shallow means the VALUES are copied, and what that costs differs per kind:
///
/// * a scalar is just bytes;
/// * a STRING cannot be shared at all on this target — a string block is copy-on-acquire,
///   freed outright by `__rt_decref_any` — so the copy takes its own bytes. Sharing them made
///   `$q->name = "second"` free what `$p->name` still pointed at, and the original then read
///   four bytes of the allocator's free-list link;
/// * an OBJECT property is deliberately shared: `$k->inner->x = 42` shows on both, which is
///   what shallow means and what php does;
/// * an ARRAY property is copy-on-write, so appending to one leaves the other at its length;
/// * `__clone()` runs on the copy after the values are in place.
///
/// The loop at the end is there because a clone allocates: a retain one too many would grow
/// the heap and print nothing different.
#[test]
fn test_cli_wasm_clone_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_clone");
    let php_path = dir.join("main.php");
    fs::write(&php_path, CLONE_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the clone probe");
    assert!(
        output.status.success(),
        "clone compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the clone probe under Node");
    assert!(
        run.status.success(),
        "clone probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), CLONE_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Closures created inside class methods compile and answer `static::` for the CALLED class.
///
/// main's lowering captures the called-class id into every closure a method creates, through
/// `Op::LoadCalledClassId`, so every such closure was refused on this target. The arrow
/// function also reads `$this`, whose boxed capture was freed while the descriptor held it
/// until a released owned capture stopped being taken over without a reference.
#[test]
fn test_cli_wasm_closures_created_in_methods_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_method_closures");
    wasm_inventory_expect_php_output(
        &dir,
        "main.php",
        r#"<?php
class C {
    public int $n = 5;
    public function who(): string { $f = function(): string { return static::class; }; return $f(); }
    public function twice(int $x): int { $g = fn(int $y): int => $y * 2 + $this->n; return $g($x); }
    public static function swho(): string { $f = function(): string { return static::class; }; return $f(); }
}
class D extends C {}
echo (new C())->who(), " ", (new D())->who(), "\n";
echo (new D())->twice(10), "\n";
echo C::swho(), " ", D::swho(), "\n";
"#,
        &[Op::LoadCalledClassId],
        &[],
        "C D\n25\nC D\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the decimal arithmetic on `wasm32-wasi` answers exactly what php-src answers.
///
/// bcmath is a REIMPLEMENTATION on this target, not a port: the native backend links
/// `elephc-bcmath`, and a wasm module links nothing, so every digit of every answer below
/// comes out of `codegen_wasm/bcmath.rs`. That makes a broad comparison the only honest test —
/// a handful of happy cases would say nothing about the carry, the borrow or the sign rules.
///
/// Every expected line was MEASURED against php-src 8.5.10. The ones that carry a rule:
///
/// - `0.005 + 0.004` is `0.00` at scale 2. bc TRUNCATES, it does not round.
/// - `1 + 2` is `3.00`, not `3`: the result is always rendered at the full scale.
/// - `-0.5 + 0.5` is `0.00`, not `-0.00`. A zero has no sign however it was reached.
/// - The 20-by-20-digit product is exact at 40 digits, which is the point of the whole
///   representation — one decimal digit per byte, schoolbook columns, no float anywhere.
/// - All four sign combinations of `bcdivmod` are asked, because the quotient truncates
///   toward zero while the remainder takes the DIVIDEND's sign, and those two rules disagree
///   about `7 / -2`: php answers `[-3, 1.00]`.
/// - `.5`, `5.` and `+5` are well-formed to php and must parse; `nope` is not and raises a
///   catchable `ValueError`, while a zero divisor raises `DivisionByZeroError`.
#[test]
fn test_cli_wasm_decimal_arithmetic_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_bcmath");
    let php_path = dir.join("main.php");
    fs::write(&php_path, PROBE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the bcmath probe");
    assert!(
        output.status.success(),
        "bcmath probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the bcmath probe under Node");

    // php-src is the reference, not this test's own expectation — so the two are compared to
    // each other as well as to the pinned text, and a php that is not installed skips only
    // the first of those.
    let expected = concat!(
            "s1=2\n",
            "s2=4\n",
            "add 1+2=3.00\n",
            "add 149.99+32.99=182.98\n",
            "add 0.005+0.004=0.00\n",
            "add -5+3=-2.00\n",
            "add 5+-3=2.00\n",
            "add -5+-3=-8.00\n",
            "add 999.99+0.01=1000.00\n",
            "add 1.5+2.25 s4=3.7500\n",
            "add 0+0=0.00\n",
            "add big=123456789012345678901234567891.00\n",
            "add +5+1=6.00\n",
            "add .5+1=1.50\n",
            "add 5.+1=6.00\n",
            "add -0.5+0.5=0.00\n",
            "mul 149.99*0.22=32.99\n",
            "mul 2*3=6.00\n",
            "mul -2*3=-6.00\n",
            "mul -2*-3=6.00\n",
            "mul 0.1*0.1=0.01\n",
            "mul 0.1*0.1 s4=0.0100\n",
            "mul 1.5*0=0.00\n",
            "mul big=1219326311370217952237463801111263526900\n",
            "dm 182.98/10=[18,2.98]\n",
            "dm 7/2=[3,1.00]\n",
            "dm -7/2=[-3,-1.00]\n",
            "dm 7/-2=[-3,1.00]\n",
            "dm -7/-2=[3,-1.00]\n",
            "dm 1/3 s4=[0,1.0000]\n",
            "dm 100/7=[14,2.00]\n",
            "dm 0/5=[0,0.00]\n",
            "zero=DivisionByZeroError\n",
            "bad=ValueError\n",
            "done\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and the digit runtime disagree"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Writes through a declared `array` — parameter, by-reference parameter and property.
///
/// A declared `array` is a boxed value, so `$a[] = $v` and `$a[$k] = $v` write inside its cell:
/// a list stays a list while its keys stay dense, turns into a hash for a string or sparse key,
/// and a concrete list handed to the parameter is rebuilt as cells on its first write. The
/// caller's array is untouched by a by-value parameter's write, and shared by a by-reference
/// one. `$this->items[] = $v` copies the property's cell first, so a copy of the property taken
/// earlier keeps its own elements.
#[test]
fn test_cli_wasm_declared_array_writes_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_declared_array_writes");
    let php_path = dir.join("main.php");
    fs::write(&php_path, DECLARED_ARRAY_WRITES_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the probe to WASM");
    assert!(
        output.status.success(),
        "compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the probe under Node");
    assert!(
        run.status.success(),
        "the probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php 8.5's own output for the same file.
    assert_eq!(String::from_utf8_lossy(&run.stdout), "3\nx,y,tail,v\n1 2 2 3\n0,k\n2 1\na,b,c\n");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `get_declared_classes()` and `spl_classes()` answer this module's own world.
///
/// Neither is a runtime question here: the program IS the world, so both fold to a list laid
/// out when the module is built. What the test pins is that the list is the module's and not a
/// copy of the host php's — the user's classes are in it, in declaration order, and a class
/// php-src has but this program never declared is not.
///
/// `spl_classes()` is the one that could be mistaken for a capability claim. It is not: php's
/// own is a directory of the extension, `extension_loaded('SPL')` already answers true on this
/// target, and a program that goes on to instantiate one of the entries this backend does not
/// serve is refused at compile time — which is a better answer than a catalogue that hides
/// half of ext/spl.
#[test]
fn test_cli_wasm_declared_class_lists_are_this_modules_own() {
    let dir = make_cli_test_dir("elephc_cli_wasm_declared_classes");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
class Alpha {}
interface Marker {}
class Beta extends Alpha implements Marker {}

$declared = get_declared_classes();
echo "alpha=", in_array("Alpha", $declared) ? "y" : "n", "\n";
echo "beta=", in_array("Beta", $declared) ? "y" : "n", "\n";
// An interface is not a class, in php and here.
echo "marker=", in_array("Marker", $declared) ? "y" : "n", "\n";
// A name the program never declared is not in the program's world.
echo "absent=", in_array("Nope", $declared) ? "y" : "n", "\n";

$spl = spl_classes();
echo "splstack=", in_array("SplStack", $spl) ? "y" : "n", "\n";
echo "arrayobject=", in_array("ArrayObject", $spl) ? "y" : "n", "\n";
// `stdClass` belongs to Core, not to ext/spl.
echo "stdclass=", in_array("stdClass", $spl) ? "y" : "n", "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the declared-class probe");
    assert!(
        output.status.success(),
        "declared-class probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the declared-class probe under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "alpha=y\n",
            "beta=y\n",
            "marker=n\n",
            "absent=n\n",
            "splstack=y\n",
            "arrayobject=y\n",
            "stdclass=n\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies PHP's IMPLICIT coercion at a declared `int` return, on its accepting paths.
///
/// This is a DIFFERENT operation from `(int)`, which is why it has its own runtime: `(int)`
/// truncates a float in silence, while a return that loses a fraction is `Deprecated`; and
/// `(int)` reads a leading-numeric string as its prefix, while a return rejects it outright.
/// Every value and every diagnostic below is php-src 8.5.6's own, in php-src's order; the
/// rules were transcribed from `zend_verify_return_type` and validated against a 1200-value
/// random sweep before any of this WAT was written.
#[test]
fn test_cli_wasm_declared_int_return_coerces_like_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_return_coercion");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function ri(mixed $v): int { return $v; }
class Calc { public function pick(array $xs): int { $t = 0; foreach ($xs as $x) { $t = $x; } return $t; } }
echo ri(7), "\n";
echo ri(true), "\n";
echo ri(false), "\n";
echo ri(5.0), "\n";
echo ri(5.7), "\n";
echo ri(-5.7), "\n";
echo ri("42"), "\n";
echo ri("  8  "), "\n";
echo ri("3.9"), "\n";
echo ri("1e-3"), "\n";
echo ri(-9223372036854775808.0), "\n";
echo (new Calc())->pick([1, 7.5]), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the declared-int return coercion to WASM");
    assert!(
        output.status.success(),
        "declared-int return coercion compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the return coercion under Node");
    assert!(
        run.status.success(),
        "the accepting coercion paths must not terminate: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // `-9223372036854775808.0` is exactly -2^63 and IS in range; `9223372036854775807.0`
    // rounds UP to 2^63 as a double and is not, which the fatal test below covers.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "7\n", "1\n", "0\n", "5\n", "5\n", "-5\n", "42\n", "8\n", "3\n", "0\n",
            "-9223372036854775808\n", "7\n",
        )
    );

    // php-src reports exactly these five, in this order. A float and a float-shaped STRING
    // carry different wordings, and the string is quoted with its original bytes, padding
    // included. The project's WASM convention drops php-src's ` in <file> on line <n>` tail.
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        stderr.lines().collect::<Vec<&str>>(),
        vec![
            "Deprecated: Implicit conversion from float 5.7 to int loses precision",
            "Deprecated: Implicit conversion from float -5.7 to int loses precision",
            r#"Deprecated: Implicit conversion from float-string "3.9" to int loses precision"#,
            r#"Deprecated: Implicit conversion from float-string "1e-3" to int loses precision"#,
            "Deprecated: Implicit conversion from float 7.5 to int loses precision",
        ],
        "deprecations must match php-src's set and order"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies this target's DEFLATE reads what zlib writes, across all three block types.
///
/// The codec is a reimplementation: the native backend links zlib, and a wasm module links
/// nothing, so RFC 1951 is written in `codegen_wasm/zlib.rs`. The half that MUST be exact is
/// the decompressor, because the bytes it is handed may have come from zlib — so the streams
/// below were produced by zlib itself and are embedded byte for byte:
///
/// - a fixed-Huffman block (BTYPE=1), which is what zlib picks for short repetitive input,
/// - a DYNAMIC-Huffman block (BTYPE=2) over 3000 bytes of this repository's own prose, which
///   is the only case that exercises the code-length alphabet, the 16/17/18 repeat codes and
///   two runtime-built canonical decoders,
/// - a STORED block (BTYPE=0) from level 0, where the bytes are copied rather than coded,
/// - and the zlib-wrapped form, whose two-byte header and Adler-32 trailer `gzuncompress`
///   validates before inflating.
///
/// The compressor is NOT exact and is not asserted to be. It emits one fixed-Huffman block
/// with lazy LZ77, which is valid DEFLATE that any decompressor reads but not byte-identical
/// to zlib's: on `examples/gzip`'s input it answers 39 bytes where zlib answers 40, because
/// zlib's windowed buffering splits the long match one byte earlier. What IS asserted is that
/// everything this module compresses, it decompresses — including the empty string, a single
/// byte, and text with a tail no earlier window contains.
#[test]
fn test_cli_wasm_deflate_reads_what_zlib_writes() {
    let dir = make_cli_test_dir("elephc_cli_wasm_zlib");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ZLIB_PROBE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the zlib probe");
    assert!(
        output.status.success(),
        "zlib probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the zlib probe under Node");
    let expected = concat!(
            "fixed=ok\n",
            "dynamic-prose=ok\n",
            "dynamic-json=ok\n",
            "stored=ok\n",
            "wrapped=ok\n",
            "self-raw=ok\n",
            "self-wrapped=ok\n",
            "self-varied=ok\n",
            "self-varied-wrapped=ok\n",
            "self-empty=ok\n",
            "self-one=ok\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    // php-src decodes the same embedded streams, so the two are compared to each other as
    // well as to the pinned text.
    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and this target's codec disagree"
        );
    }

    // A stream that is not DEFLATE answers `false` rather than trapping or decoding garbage.
    // php also prints `Warning: gzinflate(): data error` on STDOUT here and this target does
    // not, which is why these cases are a separate program rather than lines of the one above.
    fs::write(
        &php_path,
        r#"<?php
echo gzinflate("not a deflate stream") === false ? "corrupt
" : "?
";
echo gzuncompress("xx") === false ? "short
" : "?
";
echo gzuncompress("zzzzzzzz") === false ? "badheader
" : "?
";
echo gzinflate("") === false ? "empty
" : "?
";
"#,
    )
    .unwrap();
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the corrupt-input probe");
    assert!(
        output.status.success(),
        "corrupt-input probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the corrupt-input probe under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "corrupt\nshort\nbadheader\nempty\n"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the builtins lowered to a single WebAssembly instruction match php-src exactly.
///
/// `floor`, `ceil` and `sqrt` are bit-for-bit identities with their WebAssembly counterparts,
/// which the negative-zero case pins: `ceil(-0.5)` is `-0`, not `0`. `count` reads the container
/// header. `abs` is the one with an argument-dependent shape — integral in, integral out.
#[test]
fn test_cli_wasm_direct_builtins_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_direct_builtins");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function ints(int $n): void { echo abs($n), "\n"; }
function floats(float $x): void { echo abs($x), "|", floor($x), "|", ceil($x), "|", sqrt(abs($x)), "\n"; }
ints(-3); ints(3); ints(0);
floats(3.7); floats(-3.2); floats(-0.5); floats(0.0);
$a = [1, 2, 3];
echo count($a), "\n";
$h = ['x' => 1, 'y' => 2];
echo count($h), "\n";
$e = [];
echo array_is_list($a) ? "list" : "not", "|", array_is_list($e) ? "list" : "not", "\n";
function arrays(array $xs, int $n): void {
    $v = array_values($xs);
    $k = array_keys($xs);
    $v[0] = 99;
    echo in_array($n, $xs, true) ? "y" : "n", "|", count($k), "|", $k[1], "|", $xs[0], ",", $v[0], "\n";
}
arrays([7, 8, 9], 8);
arrays([7, 8, 9], 5);
function folds(array $xs): void {
    $r = array_reverse($xs);
    echo array_sum($xs), "|", array_product($xs), "|", $r[0], ",", $r[2], "\n";
}
folds([1, 2, 3]);
echo array_sum($e), "|", array_product($e), "|", count(array_reverse($e)), "\n";
function pairs(int $p, int $q): void {
    echo max($p, $q), "|", min($p, $q), "|", intdiv($p, $q), "\n";
}
pairs(7, 2);
pairs(-7, 2);
$filled = array_fill(0, 3, 7);
echo count($filled), "|", $filled[2], "|", count(array_fill(0, 0, 9)), "\n";
function needles(string $h, string $n): void {
    echo str_contains($h, $n) ? 1 : 0, str_starts_with($h, $n) ? 1 : 0, str_ends_with($h, $n) ? 1 : 0, "\n";
}
needles("hello", "ell");
needles("hello", "");
needles("he", "hello");
needles("", "");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the direct builtins to WASM");
    assert!(
        output.status.success(),
        "direct builtin compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the direct builtins under Node");
    assert!(
        run.status.success(),
        "direct builtins trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5's own output for the same program.
    let expected = concat!(
        "3\n",
        "3\n",
        "0\n",
        "3.7|3|4|1.9235384061671\n",
        "3.2|-4|-3|1.7888543819998\n",
        "0.5|-1|-0|0.70710678118655\n",
        "0|0|0|0\n",
        "3\n",
        "2\n",
        "list|list\n",
        "y|3|1|7,99\n",
        "n|3|1|7,99\n",
        "6|6|3,1\n",
        "0|1|0\n",
        "7|2|3\n",
        "2|-7|-3\n",
        "3|7|0\n",
        "100\n",
        "111\n",
        "000\n",
        "111\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);
    assert!(
        run.stderr.is_empty(),
        "these builtins diagnose nothing: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies directory iteration answers what php-src answers, under Node.
///
/// The interesting part is not the walk, it is the two entries php reports that the host may not
/// enumerate. Whether `fd_readdir` yields `.` and `..` is the HOST's choice — wasmtime does, node
/// does not — so the runtime reports them itself and skips them wherever the host also produces
/// them. Without that, the same module lists a different directory depending on who runs it.
///
/// The walks are BOUNDED on purpose. A cursor that fails to advance makes `readdir` answer the
/// same name forever, which hangs an unbounded loop instead of failing it — that is exactly how
/// the first cookie-driven cursor got through this test and was caught by the example sweep
/// instead. A counter turns non-termination into a wrong count.
///
/// The rest pins what a cursor is: two handles on one directory advance independently, an
/// exhausted handle keeps answering `false`, and `rewinddir` starts it over. `opendir` on a plain
/// file and on a missing path both answer `false`, which is `O_DIRECTORY` doing its work.
///
/// Only the first two entries are pinned by POSITION. The order of the rest is the filesystem's —
/// php lists `two.txt` before `one.txt` here, by creation order rather than name — so they are
/// checked by membership, which is the part that is actually this backend's to get right.
///
/// Every expected byte is php-src 8.5's own output for the same program, run in the same
/// directory — the listing is the directory's real contents, so the test builds one of its own.
#[test]
fn test_cli_wasm_directory_iteration_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_opendir");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/one.txt"), "1").unwrap();
    fs::write(dir.join("sub/two.txt"), "2").unwrap();
    // A listing too big for the snapshot's first allocation, so the growth path is walked
    // rather than assumed: 300 entries of this width are past 4 KiB and force two doublings.
    fs::create_dir_all(dir.join("many")).unwrap();
    for index in 0..300 {
        fs::write(dir.join(format!("many/entry_{index:04}.txt")), "x").unwrap();
    }
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
$a = opendir("sub");
$b = opendir("sub");
echo readdir($a), "|", readdir($a), "|", readdir($b), "\n";

$c = opendir("sub");
$n = 0;
$seen = "";
// The guard is the point, not a formality: a cursor that fails to advance makes `readdir`
// answer forever, and an unbounded loop HANGS the test rather than failing it. Breaking out
// turns that into a count this assertion can catch.
while ($n < 50) {
    $e = readdir($c);
    if ($e === false) { break; }
    if ($n < 2) { echo "[", $e, "]"; } else { $seen = $seen . "/" . $e; }
    $n = $n + 1;
}
echo "\n", $n, "\n";
echo strpos($seen, "one.txt") !== false ? "has-one\n" : "no-one\n";
echo strpos($seen, "two.txt") !== false ? "has-two\n" : "no-two\n";
var_dump(readdir($c));
rewinddir($c);
echo readdir($c), "\n";
closedir($c);

var_dump(@opendir("main.php"));
var_dump(@opendir("nope"));

// A listing the snapshot cannot hold in its first allocation still walks to the end exactly
// once: 300 files plus the two php always reports.
$big = opendir("many");
$count = 0;
while ($count < 1000) {
    $e = readdir($big);
    if ($e === false) { break; }
    $count = $count + 1;
}
echo "many=", $count, "\n";
closedir($big);

closedir($a);
closedir($b);
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the directory-iteration probe to WASM");
    assert!(
        output.status.success(),
        "directory iteration compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true,
                        preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the directory-iteration probe under Node");
    assert!(
        run.status.success(),
        "directory iteration probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            ".|..|.\n",
            "[.][..]\n",
            "4\n",
            "has-one\n",
            "has-two\n",
            "bool(false)\n",
            ".\n",
            "bool(false)\n",
            "bool(false)\n",
            "many=302\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `$obj->$name` with a name computed at run time, which the property hash answers.
///
/// Nothing at compile time knows which property the name means, so the access goes to the object's
/// dynamic-property hash — and that is only the right destination when no declared slot could have
/// answered instead, which is what the gate checks. `stdClass` is the shape this is really for.
///
/// The second probe is the one that matters most, because it crosses the two spellings: a LITERAL
/// write read back through a computed name, and a computed write read back literally. Both reach
/// the same hash through the same key helper, which is the point — the native backend routed them
/// to two different places and printed the null sentinel as `9223372036854775806` for three of
/// these four cases.
///
/// A miss warns, exactly as php does, EXCEPT inside `isset`/`empty`/`??` — those ask whether the
/// property is there, and php answers silently. The `isset` cases in the first probe are what pin
/// that, since a warning there would show up on stderr.
#[test]
fn test_cli_wasm_dynamic_property_matches_php() {
    for (label, source, expected, expected_stderr) in [
        (
            "shapes",
            DYNAMIC_PROPERTY_SOURCE,
            DYNAMIC_PROPERTY_EXPECTED,
            "",
        ),
        (
            "both spellings",
            DYNAMIC_PROPERTY_PATHS_SOURCE,
            DYNAMIC_PROPERTY_PATHS_EXPECTED,
            "",
        ),
        // The read this target refused outright until the warning existed. php answers null and
        // names the property; what it does NOT carry here is php's ` in <file> on line N`, which
        // is this target's standing convention for every warning.
        (
            "a name that was never written",
            DYNAMIC_PROPERTY_MISS_SOURCE,
            "[]\n",
            "Warning: Undefined property: C::$missing\n",
        ),
    ] {
        if node_missing_skips_test() {
            return;
        }

        let dir = make_cli_test_dir(&format!(
            "elephc_cli_wasm_dynamic_property_{}",
            label.replace(' ', "_")
        ));
        let php_path = dir.join("main.php");
        fs::write(&php_path, source).unwrap();

        let output = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&php_path)
            .output()
            .expect("failed to compile the dynamic-property probe");
        assert!(
            output.status.success(),
            "{label}: compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let runner = dir.join("run.mjs");
        fs::write(
            &runner,
            r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
        )
        .unwrap();

        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join("main.wasm"))
            .current_dir(&dir)
            .output()
            .expect("failed to run the dynamic-property probe under Node");
        assert!(
            run.status.success(),
            "{label}: the probe trapped: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "{label}");
        assert_eq!(
            String::from_utf8_lossy(&run.stderr),
            expected_stderr,
            "{label}: the diagnostics do not match php's"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

/// Enums: string-backed, int-backed and pure, read through `->value` and `->name`, compared
/// by identity, and passed to a typed parameter.
#[test]
fn test_cli_wasm_enums_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_enums");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ENUM_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the enum probe");
    assert!(
        output.status.success(),
        "enum compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the enum probe under Node");
    assert!(
        run.status.success(),
        "enum probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), ENUM_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `explode` builds php-src's array, empty pieces included.
///
/// Every separator is a boundary, so a leading or trailing one yields an EMPTY element rather
/// than being trimmed, and the tail after the last separator is always pushed — which is why
/// `explode(",", "")` is `[""]`, one empty element, and never the empty array. The results are
/// read back through `implode`, so a wrong element COUNT shows up as well as wrong contents.
///
/// An empty separator raises php-src's ValueError outright, unlike `str_pad`'s empty pad which
/// only raises when it would be used: there is no split it could mean, and the scan would not
/// advance. The `$limit` form is refused — a positive limit caps the count with the remainder in
/// the last element, a negative one drops from the END, and zero behaves as one.
#[test]
fn test_cli_wasm_explode_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_explode");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function e(string $sep, string $s): void { echo "[", implode("|", explode($sep, $s)), "]"; }
e(",", "a,b,c"); e(",", "a"); e(",", ""); e(",", ",a"); e(",", "a,"); echo "\n";
e(",", ",,"); e("--", "a--b"); e(",", "a,,b"); e("ab", "1ab2ab3"); e("\x00", "a\x00b"); echo "\n";
function guard(string $sep, string $s): void {
    try { echo "[", implode("|", explode($sep, $s)), "]"; } catch (\ValueError $x) { echo "V:", $x->getMessage(); }
}
guard("", "abc"); echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("compilation failed to run");
    assert!(
        output.status.success(),
        "compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run under Node");
    if !run.status.success() && String::from_utf8_lossy(&run.stderr).contains("CompileError") {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    assert!(
        run.status.success(),
        "trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"[a|b|c][a][][|a][a|]\n".as_slice(),
        b"[||][a|b][a||b][1|2|3][a|b]\n".as_slice(),
        b"[V:explode(): Argument #1 ($separator) must not be empty\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the extension set `extension_loaded()` reports is the one this target actually serves.
///
/// The list is an assertion about the compiler, so it is checked against the compiler rather than
/// pinned as a constant: for every extension reported LOADED a representative function must
/// compile here, and for every one php-src and the native backend report that this target does
/// not, a representative function must be REFUSED. The two halves together are what stops the
/// answer drifting from reality in either direction — implementing `date()` makes this fail until
/// the list admits `date`, and removing a lowering makes it fail until the list drops it.
///
/// That the two backends now disagree is the point rather than a defect. Native's rule is "what
/// this binary provides" — it already answers `curl: no` where the comparison host answers yes —
/// and applying that same rule to a module that links nothing gives a smaller set. Reporting
/// `pcre` loaded here would make `if (extension_loaded('pcre')) { preg_match(...); }` take the
/// branch and then fail to COMPILE, which is the one outcome the builtin exists to prevent.
#[test]
fn test_cli_wasm_extension_loaded_set_is_honest() {
    let dir = make_cli_test_dir("elephc_cli_wasm_extension_set");
    let php_path = dir.join("main.php");

    // (extension, a function or class that belongs to it, whether this target serves it)
    let probes = [
        ("standard", r#"echo strtoupper("a");"#, true),
        ("SPL", r#"$s = new SplStack(); echo 1;"#, true),
        ("json", r#"echo json_encode([1]);"#, true),
        ("pcre", r#"echo preg_match("/a/", "a");"#, true),
        ("bcmath", r#"echo bcadd("1", "2");"#, true),
        ("zlib", r#"echo strlen(gzdeflate("aaaa"));"#, true),
        ("date", r#"echo date("Y");"#, false),
        ("ctype", r#"echo ctype_digit("1") ? 1 : 0;"#, true),
        ("mbstring", r#"echo mb_strlen("abc");"#, false),
        ("Reflection", r#"$r = new ReflectionClass("stdClass"); echo $r->getName();"#, false),
        ("Zend OPcache", r#"echo opcache_get_status() === false ? "f" : "t";"#, true),
    ];

    for (extension, code, served) in probes {
        fs::write(&php_path, format!("<?php\n{code}\n")).unwrap();
        let compiles = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&php_path)
            .output()
            .expect("failed to run the extension probe")
            .status
            .success();
        assert_eq!(
            compiles, served,
            "{extension}: the loaded-extension list says served={served}, but a representative \
             function {}",
            if compiles { "compiles" } else { "is refused" }
        );
    }

    // And the builtin itself reports exactly that set.
    fs::write(
        &php_path,
        r#"<?php
// The name must be a literal: the set is settled when the module is built, and a runtime name
// has nothing to resolve against, which the audit refuses rather than guesses at.
echo "json=", extension_loaded("json") ? "y" : "n", "\n";
echo "JSON=", extension_loaded("JSON") ? "y" : "n", "\n";
echo "standard=", extension_loaded("standard") ? "y" : "n", "\n";
echo "SPL=", extension_loaded("SPL") ? "y" : "n", "\n";
echo "Core=", extension_loaded("Core") ? "y" : "n", "\n";
echo "pcre=", extension_loaded("pcre") ? "y" : "n", "\n";
echo "bcmath=", extension_loaded("bcmath") ? "y" : "n", "\n";
echo "zlib=", extension_loaded("zlib") ? "y" : "n", "\n";
echo "ctype=", extension_loaded("ctype") ? "y" : "n", "\n";
echo "date=", extension_loaded("date") ? "y" : "n", "\n";
echo "Reflection=", extension_loaded("Reflection") ? "y" : "n", "\n";
echo "Zend OPcache=", extension_loaded("Zend OPcache") ? "y" : "n", "\n";
echo "curl=", extension_loaded("curl") ? "y" : "n", "\n";
echo count(get_loaded_extensions()), "|", count(get_loaded_extensions(true)), "\n";
"#,
    )
    .unwrap();
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the extension-set probe");
    assert!(
        output.status.success(),
        "extension-set probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the extension-set probe under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "json=y\n",
            "JSON=y\n",       // php compares the canonical name case-insensitively
            "standard=y\n",
            "SPL=y\n",
            "Core=y\n",
            "pcre=y\n",     // a subset: a construct outside it is a named compile error
            "bcmath=y\n",   // likewise — `bcsub` is refused, `bcadd` is served
            "zlib=y\n",
            "ctype=y\n",     // a subset too: the string form is served, the int fallback refused
            "date=n\n",
            "Reflection=n\n",
            "Zend OPcache=y\n", // opcache_get_status() is served (it answers false)
            "curl=n\n",
            "9|1\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the file family round-trips real files under a preopened directory.
///
/// WASI Preview 1 is capability-based: a module reaches no path at all unless the host
/// preopens a directory for it, so the runner below passes `preopens` and the runtime resolves
/// every path against the first preopened fd. Without one, each of these answers PHP's failure
/// value, which is also what a host that grants no filesystem should produce.
///
/// A stream handle is a boxed Mixed cell carrying the WASI fd as a resource payload, which is
/// what lets it live in a local and be passed to `fwrite`/`fread`/`fclose` like any other value.
///
/// Every expected byte is php-src 8.5.6's own answer for the same program, with one documented
/// exception: php-src's open-failure warnings name the path and the errno
/// (`fopen(nope.txt): Failed to open stream: No such file or directory`) and it warns for a
/// failed `unlink` too. These are the NATIVE backend's shorter wording, so the two Elephc
/// targets agree; the VALUES are php-src's exactly.
#[test]
fn test_cli_wasm_file_round_trip_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_files");

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({
  version: "preview1",
  args: ["m"],
  env: {},
  preopens: { ".": "." },
  returnOnExit: true,
});
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
$f = fopen("out.txt", "w");
echo "w:", fwrite($f, "hello\n"), ",", fwrite($f, "world\n"), "\n";
fclose($f);

$g = fopen("out.txt", "r");
echo "r:[", fread($g, 6), "][", fread($g, 99), "][", fread($g, 4), "]\n";
echo "close:", fclose($g) ? "1" : "0", "\n";

$a = fopen("out.txt", "a");
fwrite($a, "again\n");
fclose($a);
echo "appended:[", file_get_contents("out.txt"), "]\n";

echo "put:", file_put_contents("two.txt", "abc"), "\n";
echo "get:[", file_get_contents("two.txt"), "]\n";
echo "exists:", file_exists("two.txt") ? "1" : "0", "\n";
echo "unlink:", unlink("two.txt") ? "1" : "0", "\n";
echo "gone:", file_exists("two.txt") ? "1" : "0", "\n";

echo "missing-open:", fopen("nope.txt", "r") === false ? "false" : "handle", "\n";
echo "missing-get:", file_get_contents("nope.txt") === false ? "false" : "value", "\n";
echo "missing-unlink:", unlink("nope.txt") ? "1" : "0", "\n";
unlink("out.txt");
"#,
    )
    .unwrap();

    let built = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the file round trip to WASM");
    assert!(
        built.status.success(),
        "the file round trip must compile: {}",
        String::from_utf8_lossy(&built.stderr)
    );

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the file round trip under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "w:6,6\n",
            "r:[hello\n][world\n][]\n",
            "close:1\n",
            "appended:[hello\nworld\nagain\n]\n",
            "put:3\n",
            "get:[abc]\n",
            "exists:1\n",
            "unlink:1\n",
            "gone:0\n",
            "missing-open:false\n",
            "missing-get:false\n",
            "missing-unlink:0\n",
        ),
        "php-src's own answers ({})",
        String::from_utf8_lossy(&run.stderr)
    );
    // The two open failures warn; the wording is the native backend's, not php-src's richer one.
    assert_eq!(
        String::from_utf8_lossy(&run.stderr),
        concat!(
            "Warning: fopen(): Failed to open stream\n",
            "Warning: file_get_contents(): Failed to open stream\n",
        ),
    );
    // Every file the program made must be gone: `unlink` has to reach the real directory.
    assert!(!dir.join("out.txt").exists(), "out.txt must be unlinked");
    assert!(!dir.join("two.txt").exists(), "two.txt must be unlinked");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies every exit out of one `try` runs the finalizer under Node, not just the first.
///
/// The native-side probe for this lives in `codegen::exceptions`; the defect was in EIR lowering
/// and so belonged to both backends, but it surfaced HERE first — `examples/control-flow-
/// normalization` started compiling to `wasm32-wasi` and printed `1 item3 items` where php-src
/// prints `1 item\n3 items\n`, because the trailing `return;` left through a finalizer that the
/// earlier `return` had already consumed. Keeping a WASM copy is what stops the backend half of
/// that answer from regressing on its own.
#[test]
fn test_cli_wasm_finally_runs_on_every_exit() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_finally_every_exit");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function report(int $count): void {
    try {
        if ($count > 1) {
            echo $count . " items";
            return;
        }
        echo "1 item";
        return;
    } finally {
        echo "\n";
    }
}

function loopExits(): string {
    $seen = "";
    foreach ([1, 2, 3, 4] as $v) {
        try {
            if ($v === 2) {
                continue;
            }
            if ($v === 4) {
                break;
            }
            $seen .= "v" . $v;
        } finally {
            echo "[f:" . $v . "]";
        }
    }
    return $seen;
}

report(1);
report(3);
echo loopExits(), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the finally-exit probe to WASM");
    assert!(
        output.status.success(),
        "finally-exit compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the finally-exit probe under Node");
    assert!(
        run.status.success(),
        "finally-exit probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "1 item\n3 items\n[f:1][f:2][f:3][f:4]v1v3\n"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `fprintf()` and `fscanf()` round-trip a stream the way php-src does, under Node.
///
/// `fprintf` is exact: the same format parser and `__rt_fmt_*` helpers `sprintf` uses, with the
/// bytes written to a stream instead of returned, over all three stream kinds this target has —
/// an in-memory stream, a real file, and `STDOUT`, which arrives as a bare fd rather than a
/// boxed resource.
///
/// `fscanf` serves php's TYPED fields on this target: the front end declares `array<mixed>`
/// here (the native backend keeps its `array<string>` and its raw substrings), and each
/// conversion has its own scanner, so `%d` answers an int, `%f`/`%e`/`%g` a float, `%s` a
/// string, and a field the line does not supply a real null cell. Two php answers remain
/// unreachable under any lowering, and what this test pins is that everything else matches
/// and that the two stand-ins are the nearest the return type allows:
///
/// - A matched field is the value php returns, so a program that echoes its fields matches php
///   exactly — `%.2f` written as `9.50` scans back as the float `9.5` and prints `9.5`, which
///   is what the `formatted-stream-io` example does. The NATIVE backend answers the raw
///   substring and so prints `9.50` where php prints `9.5`; this target follows php-src, by
///   decision.
/// - End of input, where php answers `false`, and a line with no non-whitespace byte, where php
///   answers `null`, both answer an EMPTY array. Both php answers are falsy, which is the
///   property `while (($row = fscanf(...)))` depends on; a program that counts the result of a
///   blank line would hit php's own `count(null)` TypeError, so there is no count to preserve.
///
/// Leading whitespace is also checked, because native gets it wrong: `"   spaced 7 1.5"`
/// answers three empty fields there and the right three here. The numeric conversions
/// themselves — signs, saturation, exponents, the stop-at-first-failure rule — are pinned by
/// `test_cli_wasm_fscanf_numeric_fields_match_php` below.
#[test]
fn test_cli_wasm_formatted_stream_io_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_formatted_io");
    let php_path = dir.join("main.php");
    let source = r#"<?php
function show($row) {
    $out = "[" . count($row) . "]";
    foreach ($row as $v) { $out = $out . " <" . $v . ">"; }
    return $out;
}

// fprintf over an in-memory stream, with width, padding and left-justification.
$f = fopen("php://temp", "r+");
$n  = fprintf($f, "%s %d %.2f\n", "alice", 30, 9.5);
$n += fprintf($f, "[%5s|%-5s|%05d]\n", "ab", "cd", 42);
echo "wrote ", $n, "\n";
rewind($f);
echo fread($f, 200);
fclose($f);

// fprintf to a real file, and to STDOUT, which is a bare fd rather than a boxed resource.
$g = fopen("io.txt", "w");
fprintf($g, "%s=%d\n", "k", 7);
fclose($g);
echo file_get_contents("io.txt");
unlink("io.txt");
fprintf(STDOUT, "std %s %d\n", "out", 1);

// fscanf over an in-memory stream with string fields only: the happy path, leading whitespace,
// a short line, a blank line, a last line with no newline, then end of input. The numeric
// conversions are pinned by the dedicated test below.
$h = fopen("php://temp", "r+");
fwrite($h, "alice 30 9.50\n");
fwrite($h, "   spaced    7   1.5   \n");
fwrite($h, "only\n");
fwrite($h, "\n");
fwrite($h, "last 1 2.5");
rewind($h);
for ($i = 0; $i < 5; $i++) { echo show(fscanf($h, "%s %s %s")), "\n"; }
if (!($row = fscanf($h, "%s %s %s"))) { echo "eof\n"; }
fclose($h);

// And over a real file, so the byte-at-a-time fd path is walked too.
file_put_contents("rows.txt", "x 1 1.0\ny 2 2.25\n");
$r = fopen("rows.txt", "r");
while (($row = fscanf($r, "%s %s %s")) && count($row) === 3) { echo show($row), "\n"; }
fclose($r);
unlink("rows.txt");

// Fields keep the text the line wrote.
$s = fopen("php://temp", "r+");
fwrite($s, "007 0012.3400\n");
rewind($s);
echo show(fscanf($s, "%s %s")), "\n";
fclose($s);
"#;
    fs::write(&php_path, source).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the formatted-io probe");
    assert!(
        output.status.success(),
        "formatted-io probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true,
  preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the formatted-io probe under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "wrote 34\n",
            "alice 30 9.50\n",
            "[   ab|cd   |00042]\n",
            "k=7\n",
            "std out 1\n",
            "[3] <alice> <30> <9.50>\n",
            "[3] <spaced> <7> <1.5>\n",   // leading and repeated whitespace
            "[3] <only> <> <>\n",         // php answers null for the two the line lacks
            "[0]\n",                      // a blank line: php answers NULL, served as the empty array
            "[3] <last> <1> <2.5>\n",     // a final line with no newline is still a line
            "eof\n",                      // php answers false at end of input
            "[3] <x> <1> <1.0>\n",        // the same, read byte-at-a-time off a real fd
            "[3] <y> <2> <2.25>\n",
            "[2] <007> <0012.3400>\n",    // string fields keep the text the line wrote
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A generator's arguments must outlive the call that created it.
///
/// The body runs lazily, after `g(...)` has returned — and by then the caller has freed the
/// temporary it passed: the Mixed cell it boxed an array into, or the concat buffer a string
/// argument pointed at. The wrapper stored those pointers as they were, so the first resume read
/// freed memory: `count(): Argument #1 ($value) must be of type Countable|array, int given` where
/// php prints 3, and a string argument that came back empty. The wrapper now takes its own
/// reference (a private copy for a string), and the frame gives it back on every exit: run to the
/// end, abandoned while suspended, or never started. The frame's release walk, for its part, no
/// longer covers a value that only borrowed its slot or handed its reference to one.
///
/// The second program measures that balance: 20000 iterations of every exit, against a control
/// that deliberately keeps one array per iteration.
#[test]
fn test_cli_wasm_generator_arguments_outlive_the_call() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_generator_arguments");
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
const code = wasi.start(instance);
console.error(`pages=${instance.exports.memory.buffer.byteLength / 65536}`);
process.exitCode = code;
"#,
    )
    .unwrap();

    let run_program = |name: &str, source: &str| -> (String, usize) {
        let path = dir.join(name);
        fs::write(&path, source).unwrap();
        for extra in [vec!["--emit-asm"], vec![]] {
            let mut command = elephc_cli_command(&dir);
            command.arg("--target").arg("wasm32-wasi");
            for flag in extra {
                command.arg(flag);
            }
            let built = command.arg(&path).output().expect("failed to invoke elephc");
            assert!(
                built.status.success(),
                "{name} failed to compile: {}",
                String::from_utf8_lossy(&built.stderr)
            );
        }
        let stem = name.trim_end_matches(".php");
        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join(format!("{stem}.wasm")))
            .current_dir(&dir)
            .output()
            .expect("failed to run under Node");
        let stderr = String::from_utf8_lossy(&run.stderr).to_string();
        assert!(run.status.success(), "{name} trapped: {stderr}");
        let final_pages: usize = stderr
            .split("pages=")
            .nth(1)
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or_else(|| panic!("{name}: the runner reported no page count"));
        let wat = fs::read_to_string(dir.join(format!("{stem}.wat"))).expect("the WAT was written");
        let initial_pages: usize = wat
            .split("(memory (export \"memory\") ")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or_else(|| panic!("{name}: the module declares no initial memory"));
        (
            String::from_utf8_lossy(&run.stdout).to_string(),
            final_pages - initial_pages,
        )
    };

    // php-src 8.5.6's own answer.
    let (stdout, _) = run_program(
        "values.php",
        r#"<?php
function g($x) { yield $x; yield $x; }
foreach (g([1, 2, 3]) as $v) {
    echo count($v), "\n";
}
function h(string $s) { yield strlen($s); yield $s; }
$t = str_repeat("ab", 3);
foreach (h($t . "x") as $v) {
    echo $v, "\n";
}
$gen = g([4, 5]);
echo count($gen->current()), "\n";
unset($gen);
for ($i = 0; $i < 3; $i++) {
    foreach (g(["k" => $i]) as $v) {
        echo $v["k"], "\n";
    }
}
// A caller's own variable, and a generator dropped while suspended: the frame's release walk
// also covered the BORROWED load of the parameter, which freed `$m` under its owner.
function gk(mixed $x): iterable { yield 1; yield $x; }
$m = $argc > 5 ? "s" : [1, 2];
$h = gk($m);
$h->current();
unset($h);
echo count($m), "\n";
$h = gk($m);
foreach ($h as $v) {}
echo count($m), "\n";
echo "done\n";
"#,
    );
    assert_eq!(stdout, "3\n3\n7\nabababx\n2\n0\n0\n1\n1\n2\n2\n2\n2\ndone\n");

    let (stdout, grew) = run_program(
        "balance.php",
        r#"<?php
function gm($x) { yield $x; yield $x; }
function gs(string $s) { yield strlen($s); yield $s; }
function ga(array $a) { yield count($a); yield $a[0]; }
class P { public int $v = 1; }
function go(P $p) { yield $p->v; yield $p->v + 1; }
$sum = 0;
for ($i = 0; $i < 20000; $i++) {
    foreach (gm([$i, 2]) as $v) { $sum += count($v); }
    foreach (gs("ab" . $i) as $v) { $sum += strlen((string) $v); }
    foreach (ga([$i, 1]) as $v) { $sum += $v; }
    foreach (go(new P()) as $v) { $sum += $v; }
    $g = gm([$i]); $sum += count($g->current()); unset($g);
    $g = gs("x" . $i); $sum += $g->current(); unset($g);
    $g = ga([$i, 5]); $sum += $g->current(); unset($g);
    $g = go(new P()); $sum += $g->current(); unset($g);
    $g = gm([$i]); unset($g);
    $g = gs("y" . $i); unset($g);
}
echo $sum, "\n";
"#,
    );
    assert_eq!(stdout, "200507780\n");

    let (_, control) = run_program(
        "control.php",
        r#"<?php
function gm($x) { yield $x; yield $x; }
$keep = [];
$sum = 0;
for ($i = 0; $i < 20000; $i++) {
    foreach (gm([$i, 2]) as $v) { $sum += count($v); }
    $keep[] = [$i, 2];
}
echo $sum, " ", count($keep), "\n";
"#,
    );
    assert!(
        control > 16,
        "the retaining control grew only {control} pages, so it cannot tell a leak from none"
    );
    assert!(
        grew <= 2,
        "20000 iterations of generator arguments grew {grew} pages (the retaining control grew \
         {control}): a reference the frame took is not given back"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `yield from`, and the iterator state a suspension has to carry for it.
///
/// Delegation is the one construct here whose resume point is ITSELF: while the inner generator
/// has values the outer comes back to the same instruction, forwards the inner's key and value,
/// and suspends again; when the inner runs out the outer does NOT suspend but falls through into
/// the rest of its body, and the `yield from` expression evaluates to the inner's `return`. The
/// probe pins all of that, two levels deep, plus php's two numbering rules: the inner's keys come
/// through as the INNER's own (`0=a;1=b` inside an outer that has already yielded key 0), and the
/// outer's counter is untouched, so its next plain `yield` continues from where IT left off.
///
/// `send()` through a delegation is the fourth case. What the caller sends belongs to the INNER's
/// suspended yield, so the step moves the frame word down before resuming it — `<one>` and
/// `<two>` are printed by the inner body, and the delegation's own `send` answers the value the
/// OUTER goes on to yield once the inner is done.
///
/// The last two cases are why this test covers more than delegation. `yield from <array>` is
/// desugared into an ordinary `foreach` before the backend sees it, which makes it the same
/// construct as a `foreach` WRITTEN inside a generator body — and that had no support at all: an
/// iterator's source and cursor live in locals this backend makes up rather than in
/// `function.locals`, so the spill walked straight past them and the cursor reloaded as whatever
/// the previous resume left. `foreach ([1, 2, 3] as $v) { yield $v; }` yielded one real value and
/// then counted forever. The frame carries three words per iterator now.
#[test]
fn test_cli_wasm_generator_delegation_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_generator_delegation");
    let php_path = dir.join("main.php");
    fs::write(&php_path, GENERATOR_DELEGATION_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the generator-delegation probe");
    assert!(
        output.status.success(),
        "generator-delegation compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(&runner, GENERATOR_RUNNER).unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the generator-delegation probe under Node");
    assert!(
        run.status.success(),
        "the generator-delegation probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        GENERATOR_DELEGATION_EXPECTED
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Generators: a `yield` SUSPENDS, and this target cannot switch stacks.
///
/// The native backend runs a generator body on a fiber and switches stacks at each yield. wasm
/// has no such primitive — but every function here is already emitted as a `br_table` state
/// machine over `$__state`, so suspending is "write the state and the locals to a heap frame and
/// return" and resuming is "read them back and re-enter the loop". `g(...)` becomes a wrapper
/// that allocates the frame and answers it as the `Generator`; the body becomes
/// `<g>__resume(frame) -> (has_value, value)`.
///
/// What this probe pins is the part that cannot be got right by accident: a LOOP across the
/// yield, with locals mutated on both sides of it. A straight-line body keeps nothing live
/// between suspensions and would pass with no frame at all, which is exactly why the first
/// working version of this looked finished and was not.
///
/// It also pins a string local built across a suspension (the frame holds its bytes between
/// resumes), two generators alive at once with a frame each, nested, and a generator that yields
/// nothing — where the body runs to its end on the first advance.
#[test]
fn test_cli_wasm_generator_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_generator");
    let php_path = dir.join("main.php");
    fs::write(&php_path, GENERATOR_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the generator probe");
    assert!(
        output.status.success(),
        "generator compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the generator probe under Node");
    assert!(
        run.status.success(),
        "the generator probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    // php-src 8.5.10's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), GENERATOR_EXPECTED);
    assert_eq!(
        String::from_utf8_lossy(&run.stderr),
        "",
        "no diagnostic belongs here"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `get_object_vars()` projects an object the way php-src does, under Node.
///
/// The projection is a walk of a class-id-indexed table, so the things that can go wrong are the
/// table's: which properties it carries, in what order, and under what tag. All three are pinned
/// here — declaration order, public only, and one property of each scalar type, since the tag
/// decides whether `__rt_hash_set` stores the slot raw, persists a copy of it, or increfs it.
///
/// The copy check is the ownership half: `$o->s` and `$copy["s"]` must both still read, which is
/// what fails if the hash took the object's own string instead of persisting one.
///
/// Every expected byte is php-src 8.5's own output for the same program.
#[test]
fn test_cli_wasm_get_object_vars_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_get_object_vars");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
class Wide {
    public int $i = 7;
    public string $s = "str";
    public float $f = 2.5;
    public bool $b = true;
    protected int $prot = 1;
    private string $priv = "hidden";
    public int $last = 99;
}

$vars = get_object_vars(new Wide());
echo count($vars), "\n";
foreach ($vars as $k => $v) {
    echo $k, "=", gettype($v), ":", $v, "\n";
}

$o = new Wide();
$copy = get_object_vars($o);
echo $o->s, "|", $copy["s"], "|", $o->i, "|", $copy["i"], "\n";

class Shut { private int $n = 1; }
echo count(get_object_vars(new Shut())), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the get_object_vars probe to WASM");
    assert!(
        output.status.success(),
        "get_object_vars compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the get_object_vars probe under Node");
    assert!(
        run.status.success(),
        "get_object_vars probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "5\n",
            "i=integer:7\n",
            "s=string:str\n",
            "f=double:2.5\n",
            "b=boolean:1\n",
            "last=integer:99\n",
            "str|str|7|7\n",
            "0\n",
        )
    );

    // A call made INSIDE a class is refused rather than answered with the public properties
    // alone: php projects what the scope can see, which there includes the private ones.
    fs::write(
        &php_path,
        r#"<?php
class Box {
    public int $pub = 1;
    private int $sec = 2;
    public function dump(): int { return count(get_object_vars($this)); }
}
echo (new Box())->dump(), "\n";
"#,
    )
    .unwrap();
    let refused = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to run the inside-class get_object_vars probe");
    assert!(
        !refused.status.success(),
        "an inside-class get_object_vars must be refused, not projected as public-only"
    );
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("called inside class Box") && stderr.contains("only the public ones"),
        "the refusal must name the scope and what it cannot project: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `gettype()` answers php-src's own spellings, settled or boxed.
///
/// These are historical names, not the type names PHP 8 prints elsewhere: an int is "integer", a
/// float "double", a bool "boolean", and null "NULL" in capitals. A settled EIR type answers at
/// compile time — the type is already decided, and a dispatch would be a slower route to the same
/// string — while a boxed value reads the cell tag. A RESOURCE is refused rather than answered,
/// because php-src distinguishes an open handle from `"resource (closed)"` and the tag alone
/// cannot tell them apart.
#[test]
fn test_cli_wasm_gettype_names_every_type_the_way_php_does() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_gettype");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
echo gettype(42), "|", gettype(3.14), "|", gettype("hi"), "|", gettype(true), "\n";
echo gettype(false), "|", gettype(null), "|", gettype([1, 2]), "|", gettype(["a" => 1]), "\n";
function pick(int $i) {
    if ($i === 0) { return 7; }
    if ($i === 1) { return "s"; }
    if ($i === 2) { return 1.5; }
    if ($i === 3) { return true; }
    if ($i === 4) { return null; }
    return [1];
}
$j = 0;
while ($j <= 5) { echo gettype(pick($j)), " "; $j = $j + 1; }
echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the gettype probe to WASM");
    assert!(
        output.status.success(),
        "gettype compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the gettype probe under Node");
    assert!(
        run.status.success(),
        "gettype must not terminate: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "integer|double|string|boolean\n",
            "boolean|NULL|array|array\n",
            "integer string double boolean NULL array \n",
        ),
        "php-src 8.5.6's own answers"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Six thousand random inserts, overwrites, unsets and appends over a hash mixing plain string
/// keys, numeric-string keys (which become integer keys) and negative-looking ones, with a copy
/// taken and modified on every step (copy-on-write) and periodic full walks. The key count, the
/// walk checksum, the digest of the final JSON and the next appended key must all equal php's.
#[test]
fn test_cli_wasm_hash_random_churn_matches_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_hash_churn");
    let source = r#"<?php
// Hash stress: random inserts / overwrites / unsets / appends over a string-keyed hash (with
// numeric-string and negative-looking keys) and an int-keyed one; checksum + final dumps.
class Rng { public static int $s = 987654321; }
function rnd(int $m): int {
    Rng::$s = (Rng::$s * 1103515245 + 12345) % 2147483648;
    return (Rng::$s >> 8) % $m;
}
$N = 6000;
$K = 300;
$h = [];
$sum = 0;
$list = [];
for ($i = 0; $i < $N; $i++) {
    $op = rnd(10);
    $k = rnd($K);
    $key = ($k % 5 == 0) ? (string)$k : (($k % 5 == 1) ? "-" . $k : "k" . $k);
    if ($op < 4) {
        $h[$key] = $i;
    } elseif ($op < 6) {
        $h[$key] = "s" . $i;
    } elseif ($op < 8) {
        if (isset($h[$key])) { unset($h[$key]); }
    } elseif ($op == 8) {
        $h[$key] = $i + 1;
    } else {
        $h[] = $i;
    }
    if ($i % 997 == 0) {
        foreach ($h as $kk => $vv) { $sum = ($sum + strlen((string)$kk) * 7 + (is_int($vv) ? $vv : strlen($vv))) % 1000000007; }
    }
    $copy = $h;
    if ($i % 211 == 0) { $copy["zz"] = 1; unset($copy["zz"]); $sum += count($copy); }
}
echo count($h), " ", $sum, "\n";
echo md5(json_encode($h)), "\n";
$h[] = 1;
$keys = array_keys($h);
echo $keys[count($keys) - 1], "\n";
"#;
    let (stdout, _) = wasm_audit_run(&dir, "hash_churn.php", source);
    assert_eq!(stdout, "826 7788490\n7a13d6c67dc291d013d133960b9a471f\n893\n");
    if let Some(php) = wasm_optional_php_stdout(&dir, "hash_churn_php.php", source) {
        assert_eq!(stdout, php);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The four associative sorts, php's key ordering, and the two searches over a hash.
///
/// Three things here are the ones a plausible-looking implementation gets wrong. Key order is
/// `zend_compare`, NOT "integers first": `"01"` compares numerically against the integer keys
/// while the integers compare as strings against `"a"` and `"B"`. The sorts are STABLE, so
/// `arsort` is not `asort` reversed — equal values keep their entry order in both. And they are
/// copy-on-write, so a copy taken before the sort keeps the original order.
#[test]
fn test_cli_wasm_hash_sorts_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_hash_sorts");
    let php_path = dir.join("main.php");
    fs::write(&php_path, HASH_SORT_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the hash-sort probe");
    assert!(
        output.status.success(),
        "hash-sort compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the hash-sort probe");

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), HASH_SORT_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `htmlspecialchars` under PHP 8.1+ defaults, invalid UTF-8 included.
///
/// The defaults are `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`, so BOTH quote styles are
/// escaped — `'` becomes `&#039;` rather than passing through as it did before 8.1 — and invalid
/// UTF-8 is replaced with U+FFFD instead of making the call return the empty string. NUL and the
/// control bytes are valid UTF-8 and pass through untouched.
///
/// The substitution span is the subtle part and is WIDER than the usual "maximal subpart": a
/// valid lead absorbs following bytes up to what it announced, stopping only at a byte that could
/// START a sequence. So `"\xc2\xc0"` is ONE replacement while `"\xc2\xc2"` is two, and a byte
/// that can never lead stands alone, making `"\xc0\x80"` two and `"\xf5\x80\x80\x80"` four.
/// A plain continuation-byte test gets 102 byte pairs wrong and passes this sample set anyway,
/// which is why the rule was settled by sweeping every pair rather than by these cases.
#[test]
fn test_cli_wasm_htmlspecialchars_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_htmlspecialchars");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function h(string $s): void { echo bin2hex(htmlspecialchars($s)), "\n"; }
h(""); h("abc"); h("<a href=\"x\">"); h("a&b"); h("it's"); h("<>&\"'");
h("h\xc3\xa9llo"); h("\xff\xfe"); h("a\xffb"); h("\x00\x01"); h("&amp;");
h("\xc3"); h("\xc3\x28"); h("\xe2\x82"); h("\xe2\x82\x28"); h("\xf0\x9f"); h("\xf0\x9f\x92"); h("\xf0\x9f\x92\xa9");
h("\xc0\x80"); h("\xed\xa0\x80"); h("\xf5\x80\x80\x80"); h("\xc2\x80"); h("\xe0\x80\x80"); h("\xf4\x90\x80\x80");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile htmlspecialchars to WASM");
    assert!(
        output.status.success(),
        "htmlspecialchars compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run htmlspecialchars under Node");
    assert!(
        run.status.success(),
        "htmlspecialchars trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "\n",
            "616263\n",
            "266c743b6120687265663d2671756f743b782671756f743b2667743b\n",
            "6126616d703b62\n",
            "697426233033393b73\n",
            "266c743b2667743b26616d703b2671756f743b26233033393b\n",
            "68c3a96c6c6f\n",
            "efbfbdefbfbd\n",
            "61efbfbd62\n",
            "0001\n",
            "26616d703b616d703b\n",
            "efbfbd\n",
            "efbfbd28\n",
            "efbfbd\n",
            "efbfbd28\n",
            "efbfbd\n",
            "efbfbd\n",
            "f09f92a9\n",
            "efbfbdefbfbd\n",
            "efbfbd\n",
            "efbfbdefbfbdefbfbdefbfbd\n",
            "c280\n",
            "efbfbd\n",
            "efbfbd\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `implode` joins an indexed string array the way php-src does.
///
/// This is the first builtin on this target that READS an array, so the shape contract is
/// deliberately narrow: the elements must be exactly `string`, because `__rt_array_get_str` reads
/// a slot as a (pointer, length) pair and a slot holding an int or a boxed Mixed is a different
/// layout. An array of `Never` — the type of a literal `[]` — is admitted alongside it, since the
/// element read never happens and the answer is the empty string.
///
/// The glue goes BETWEEN elements, so there is one fewer glue than elements: an empty array joins
/// to nothing, a single element to itself, and three empty strings joined by `,` give `,,`.
#[test]
fn test_cli_wasm_implode_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_implode");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function j(string $g, array $a): void { echo "[", implode($g, $a), "]|"; }
j(",", ["a","b","c"]); j(",", ["a"]); j("", ["a","b"]); j("--", ["x","y","z"]); echo "\n";
j(",", ["","",""]); j("\x00", ["a","b"]); j("::", ["one"]); j(" ", ["a","b","c","d","e"]); echo "\n";
j(",", ["h\xc3\xa9","llo"]); j("\xff", ["\x00","\x01"]); echo "\n";
$e = [];
echo "[", implode(",", $e), "]\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile implode to WASM");
    assert!(
        output.status.success(),
        "implode compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run implode under Node");
    assert!(
        run.status.success(),
        "implode trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"[a,b,c]|[a]|[ab]|[x--y--z]|\n".as_slice(),
        b"[,,]|[a\x00b]|[one]|[a b c d e]|\n".as_slice(),
        b"[h\xc3\xa9,llo]|[\x00\xff\x01]|\n".as_slice(),
        b"[]\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `in_array` in BOTH forms, over the (needle, element) pairs whose rule was measured.
///
/// It used to be lowered only as a strict identity scan over int slots, because the loose form
/// needs PHP's juggling. It now reuses the very comparison `==` lowers, so the loose form answers
/// the numeric-string rule: `in_array("1e1", ["a","10","b"])` is TRUE loosely and FALSE strictly,
/// and so is `in_array(" 10", ...)` — leading whitespace and all.
///
/// A needle and elements of DIFFERENT types short-circuit under `===`: PHP compares types first,
/// so `in_array(1, [1.0, 2.0], true)` is false without looking at a single element, while the
/// loose form widens and finds it.
///
/// The empty-haystack cases are here because they still have to TYPE-CHECK: the scan takes the
/// needle by value, so its shape follows the needle even when there is nothing to compare against.
#[test]
fn test_cli_wasm_in_array_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_in_array");
    let php_path = dir.join("main.php");
    fs::write(&php_path, IN_ARRAY_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the in_array probe");
    assert!(
        output.status.success(),
        "in_array compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the in_array probe under Node");
    assert!(
        run.status.success(),
        "in_array probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), IN_ARRAY_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies an include-loaded function reaches its caller through the variant dispatcher.
///
/// The body arrives from a `require`d file, so the public name has no `Function` of its own —
/// only the variants do, and WHICH one is live is runtime state. That is why `function_exists`
/// on such a name reads the group's slot instead of folding: asked BEFORE the require it must
/// answer false, and a closed-world fold would answer true. The include-once guard rides in the
/// same program — a second `require_once` of the same file must not re-run its body — and the
/// unqualified `helper` resolves in `App`, where nothing declares it.
#[test]
fn test_cli_wasm_include_loaded_function_variants_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_include_variants");
    fs::write(dir.join("lib.php"), LIB_PHP).unwrap();
    let php_path = dir.join("main.php");
    fs::write(&php_path, MAIN_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the include variants to WASM");
    assert!(
        output.status.success(),
        "include-variant compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the include variants under Node");
    assert!(
        run.status.success(),
        "include variants trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same two files.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "before:n\nlib ran\nafter:y\nbare:n\nfrom-include\n",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `isset($a[$i])` over an INDEXED array, and the `array_key_exists` half beside it.
///
/// php folds two questions into one answer — is the offset there, and is what it holds
/// non-null — and `array_key_exists` asks only the first, so a stored null is the one input
/// that separates them. The probe puts both against the same array.
///
/// The rest is boundaries: an index past the end, a negative one, an empty array, a computed
/// index that cannot be folded, and the four element storages this target keeps apart (int,
/// string, float, nested array), because only the Mixed-cell one can hold a null in bounds.
#[test]
fn test_cli_wasm_indexed_isset_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_indexed_isset");
    let php_path = dir.join("main.php");
    fs::write(&php_path, INDEXED_ISSET_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the indexed-isset probe");
    assert!(
        output.status.success(),
        "indexed-isset compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the indexed-isset probe under Node");
    assert!(
        run.status.success(),
        "indexed-isset probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), INDEXED_ISSET_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// The four IPv4 conversions and a scalar `var_dump` match php byte for byte.
///
/// `inet_pton("8.8.8.8")` is the one that matters most: its four bytes are all 0x08, which
/// print as nothing visible. Only a byte comparison catches a length or content mistake there.
#[test]
fn test_cli_wasm_ipv4_conversions_and_scalar_var_dump_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_ipv4");
    let php_path = dir.join("main.php");
    fs::write(&php_path, IPV4_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the IPv4 conversions to WASM");
    assert!(
        output.status.success(),
        "IPv4 compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the IPv4 conversions under Node");
    assert!(
        run.status.success(),
        "IPv4 conversions trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes, including the four unprintable 0x08 of inet_pton.
    let mut expected: Vec<u8> = Vec::new();
    expected.extend_from_slice(b"loopback:  127.0.0.1\n");
    expected.extend_from_slice(b"private:   192.168.1.1\n");
    expected.extend_from_slice(b"broadcast: 255.255.255.255\n");
    expected.extend_from_slice(b"int(3232235777)\n");
    expected.extend_from_slice(b"bool(false)\n");
    expected.extend_from_slice(b"packed -> 10.0.0.1\n");
    expected.extend_from_slice(b"string(4) \"");
    expected.extend_from_slice(&[8u8, 8, 8, 8]);
    expected.extend_from_slice(b"\"\n");
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// `isset()` over a property, for the two receivers that are not a plain object.
///
/// A `?Node` receiver is where the probe stops being a constant. The nullsafe chain reaches the
/// same shape but always under its own null branch, so `true` is right there; `isset($dead->n)`
/// reaches it with NOTHING having tested the receiver, and the EIR reads the probe itself as the
/// null test — its false arm IS the `n`. Answering the constant there prints `n` anyway, by way of
/// a warning php never emits and a substituted value that happens to be null, which is why this
/// asserts STDERR as well as stdout.
///
/// A static property is the other receiver, and its difficulty is the opposite one: php
/// distinguishes a typed static before its first write (`isset()` false, reading it fatals) from
/// one holding `0` (`isset()` true), and a static slot here carries no sentinel to tell them apart.
/// So the gate asks the DECLARATION — a default, or an untyped declaration php gives an implicit
/// null — and refuses the rest. What the probe pins is that the null-VALUE cases still answer
/// false: a `?int` default of null, a `?string` set and then read, and an untyped static before
/// its first write.
///
/// `test_cli_wasm_isset_matches_php` is the sibling for a LOCAL, where the answer comes from the
/// value's own tag and no property is involved.
#[test]
fn test_cli_wasm_isset_property_receivers_match_php() {
    for (label, source, expected) in [
        ("nullable receiver", ISSET_NULLABLE_SOURCE, ISSET_NULLABLE_EXPECTED),
        ("static property", ISSET_STATIC_SOURCE, ISSET_STATIC_EXPECTED),
    ] {
        if node_missing_skips_test() {
            return;
        }

        let dir = make_cli_test_dir(&format!(
            "elephc_cli_wasm_isset_{}",
            label.replace(' ', "_")
        ));
        let php_path = dir.join("main.php");
        fs::write(&php_path, source).unwrap();

        let output = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&php_path)
            .output()
            .expect("failed to compile the isset probe");
        assert!(
            output.status.success(),
            "{label}: compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let runner = dir.join("run.mjs");
        fs::write(
            &runner,
            r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
        )
        .unwrap();

        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join("main.wasm"))
            .current_dir(&dir)
            .output()
            .expect("failed to run the isset probe under Node");
        assert!(
            run.status.success(),
            "{label}: the probe trapped: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "{label}");
        // `isset` never warns in php, whatever it reaches through.
        assert_eq!(
            String::from_utf8_lossy(&run.stderr),
            "",
            "{label}: no diagnostic belongs here"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

/// `json_encode` matches php: objects, `JsonSerializable`, containers, and the default escaping.
///
/// The escaping cases are the ones no example reaches — `/` escaped, the five short forms, a
/// control byte as `\u0001`, and an astral code point as a SURROGATE PAIR. Each is a place where
/// output that merely looks like JSON would still not be php's.
#[test]
fn test_cli_wasm_json_encode_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_json");
    let php_path = dir.join("main.php");
    fs::write(&php_path, JSON_ENCODE_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile json_encode to WASM");
    assert!(
        output.status.success(),
        "json_encode compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run json_encode under Node");
    assert!(
        run.status.success(),
        "json_encode trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "{\"id\":42,\"total\":{\"currency\":\"EUR\",\"amount\":19,\"cents\":95}}\n",
            "[{\"currency\":\"USD\",\"amount\":1,\"cents\":0}]\n",
            "{\"a\":{\"currency\":\"JPY\",\"amount\":0,\"cents\":7}}\n",
            "\"quote\\\"inside\"\n",
            "\"slash\\/inside\"\n",
            "\"tab\\there\"\n",
            "\"\\u0001\"\n",
            "\"caf\\u00e9\"\n",
            "\"\\ud83d\\ude00\"\n",
            "[1,2,3]\n",
            "[]\n",
            "{\"5\":\"sparse\"}\n",
            "30.5\n",
            "0.30000000000000004\n",
            "0.3333333333333333\n",
            "1000000000000000\n",
            "10000000000000000\n",
            "1.0e+17\n",
            "1.0e-5\n",
            "1.7976931348623157e+308\n",
            "{\"name\":\"Alice\",\"age\":30,\"active\":true,\"note\":null,\"ratio\":2.5}\n",
            "{\"1\":\"one\",\"2\":\"two\",\"01\":\"leading\"}\n",
        ),
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies objects encode like php: dynamic properties follow the declared ones, a backed enum
/// is its value and a pure enum fails, a runtime subclass keeps its float property, and a cyclic
/// or over-deep graph answers `false` instead of overflowing the host stack.
#[test]
fn test_cli_wasm_json_encode_objects_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_json_objects");
    let source = r#"<?php
function t($v) { $r = json_encode($v); if ($r === false) { echo "false\n"; } else { echo $r, "\n"; } }
#[AllowDynamicProperties] class C { public int $a = 5; }
$c = new C(); $c->x = 1; $c->y = "s";
t($c);
echo count(get_object_vars($c)), "\n";
$o = new stdClass; $o->k = [1, 2];
t($o);
t(new stdClass);
enum E: int { case A = 1; case B = 2; }
enum S: string { case X = "x"; }
enum P { case Q; }
t(E::A); t([E::A, E::B]); t(S::X); t(P::Q); t([P::Q]);
class B {}
class D extends B { public float $x = 1.5; public int $y = 2; }
function encode(B $b): mixed { return json_encode($b); }
echo encode(new D()), "\n";
class Node { public mixed $next = null; public int $v = 1; }
$n = new Node(); $n->next = $n;
t($n);
function chain(int $n): Node {
    $h = new Node();
    for ($i = 0; $i < $n; $i++) { $m = new Node(); $m->next = $h; $h = $m; }
    return $h;
}
t(chain(600));
echo strlen(json_encode(chain(100))), "\n";
"#;
    let (stdout, _) = wasm_audit_run(&dir, "main.php", source);
    let php = Command::new("php").arg("-n").arg(dir.join("main.php")).output();
    if let Ok(php) = php {
        if php.status.success() {
            assert_eq!(stdout, String::from_utf8_lossy(&php.stdout), "php-src disagrees");
        }
    }
    assert_eq!(
        stdout,
        concat!(
            "{\"a\":5,\"x\":1,\"y\":\"s\"}\n3\n{\"k\":[1,2]}\n{}\n",
            "1\n[1,2]\n\"x\"\nfalse\nfalse\n",
            "{\"x\":1.5,\"y\":2}\n",
            "false\nfalse\n1519\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `==` and `!=` — PHP's LOOSE comparison — over the pairs whose rule was measured.
///
/// The string rule is php-src's `zendi_smart_strcmp`, transcribed and validated on 3000 pairs
/// against 8.5.6: 1600 from this systematic matrix and 1400 randomly generated. The naive reading
/// — "both numeric, so compare the numbers" — passes a 625-pair sample and is STILL WRONG, which
/// is why the sweep was widened; php-src additionally tracks `oflow`, set only for an
/// INTEGRAL-form string whose magnitude escapes i64, and uses it to settle the comparison without
/// converting.
///
/// That is what separates the two rules this test pins side by side:
///   "9223372036854775807" == "9223372036854775808"   is FALSE (integral form, oflow)
///   "9223372036854775807" == "9.2233720368547758e18" is TRUE  (float form, no oflow)
///   PHP_INT_MAX          == 9.2233720368547758e18    is TRUE  (values, plain widening)
///
/// KNOWN GAP, deliberately kept out of the matrix: `__rt_digits_to_f64` documents that it flushes
/// magnitudes below 1e-308 to zero, so a SUBNORMAL numeric string parses to 0.0 and
/// `"9.22e-312" == "0"` answers true where php-src answers false. That is the parser's deferral,
/// not the comparison's — the random sweep found exactly that one case out of 1400.
#[test]
fn test_cli_wasm_loose_equality_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_loose_eq");
    let php_path = dir.join("main.php");
    fs::write(&php_path, LOOSE_EQ_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the loose-equality probe");
    assert!(
        output.status.success(),
        "loose-equality compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the loose-equality probe under Node");
    assert!(
        run.status.success(),
        "loose-equality probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), LOOSE_EQ_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `md5` reproduces php-src, block boundaries included.
///
/// MD5 shares SHA-1's padding SHAPE but reads and writes every word LITTLE-endian, which is the
/// single biggest difference between them and the usual way a port of one into the other goes
/// wrong: a digest that is byte-reversed per word still looks like a plausible hash. The digest
/// bytes come out low-first within each word for the same reason. Lengths either side of every
/// boundary the padding rule turns on are covered, as they are for sha1.
#[test]
fn test_cli_wasm_md5_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_md5");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function h(string $s): void { echo md5($s), "\n"; }
h("");
h("a");
h("abc");
h("message digest");
h("The quick brown fox jumps over the lazy dog");
h("\x00\x01\xff");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile md5 to WASM");
    assert!(
        output.status.success(),
        "md5 compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run md5 under Node");
    assert!(
        run.status.success(),
        "md5 trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own digests, which are the published RFC 1321 test vectors.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "d41d8cd98f00b204e9800998ecf8427e\n",
            "0cc175b9c0f1b6a831c399e269772661\n",
            "900150983cd24fb0d6963f7d28e17f72\n",
            "f96b697d7cb7938d525a2f31aaf161d0\n",
            "9e107d9d372bb6826bd81d3542a419d6\n",
            "ffbb8cd5a232b7d906904533e9609f48\n",
            "eced9e0b81ef2bba605cbc5e2e76a1d0\n",
            "ef1772b6dff9a122358552954ad0df65\n",
            "3b0c8ac703f828b04c6c197006d17218\n",
            "652b906d60af96844ebd21b674f35e93\n",
            "b06521f39153d618550606be297466d5\n",
            "014842d480b571495a4a0363793f7367\n",
            "c743a45e0d2e6a95cb859adae0248435\n",
            "8a7bd0732ed6a28ce75f6dabc90e1613\n",
            "5f61c0ccad4cac44c75ff505e1f1e537\n",
            "020406e1d05cdc2aa287641f7ae2cc39\n",
            "e510683b3f5ffe4093d021808bc6ff70\n",
            "887f30b43b2867f4a9accceee7d16e6c\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A method call on a null receiver is php-src's uncatchable-here `Error`: the output before it
/// is flushed, the process exits 255, and the diagnostic names the method.
///
/// Reaches `throw_error`.
#[test]
fn test_cli_wasm_method_call_on_null_error_matches_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_throw_error");
    let source = r#"<?php
class Item { public int $v = 1; public function value(): int { return $this->v; } }
function maybe(int $k): ?Item { return $k > 5 ? new Item : null; }
echo "a";
echo maybe($argc)->value();
"#;
    let (stdout, stderr, code) =
        wasm_inventory_run(&dir, "throw_error.php", source, &[Op::ThrowError], &[]);
    assert_eq!(code, Some(255), "{stderr}");
    assert_eq!(stdout, "a");
    assert!(
        stderr.contains("Uncaught Error: Call to a member function value() on null"),
        "{stderr}"
    );
    if let Some(php) = wasm_inventory_php_stdout(&dir, "throw_error.php") {
        assert!(
            php.starts_with("a\nFatal error: Uncaught Error: Call to a member function value() on null"),
            "php -n disagrees: {php}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Closures whose visible parameters are `mixed`, called with several tags and with a capture.
#[test]
fn test_cli_wasm_mixed_closure_parameters_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_mixed_closure");
    let php_path = dir.join("main.php");
    fs::write(&php_path, MIXED_CLOSURE_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the Mixed-closure probe");
    assert!(
        output.status.success(),
        "Mixed-closure compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the Mixed-closure probe under Node");
    assert!(
        run.status.success(),
        "Mixed-closure probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), MIXED_CLOSURE_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// A copy of a boxed value is a cell of its own: rebinding the copy leaves the source alone.
///
/// A `mixed` parameter is shadowed by a private copy before the body can rebind it, and a
/// by-value assignment of a boxed value copies its cell — both `mixed_clone`. Sharing the cell
/// would make `relabel($o)` rewrite the caller's `$o`.
#[test]
fn test_cli_wasm_mixed_copies_do_not_share_their_cell() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_mixed_clone");
    let php_path = dir.join("main.php");
    fs::write(&php_path, MIXED_CLONE_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the probe to WASM");
    assert!(
        output.status.success(),
        "compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the probe under Node");
    assert!(
        run.status.success(),
        "the probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php 8.5's own output for the same file.
    assert_eq!(String::from_utf8_lossy(&run.stdout), "changed orig\narray:3 array:3\nstr str!\n350\n");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies WASM arithmetic over boxed Mixed operands matches php-src.
///
/// `MixedNumericBinop` carries PHP's numeric semantics for values whose type is only
/// known at runtime: integer-overflow promotion, `bool` and `null` as integers, and the
/// numeric-string rules, where the *form* decides the result type — `"7" + 5` is an
/// integer while `"7.0" + 5` is a double. A string with only a numeric prefix warns and
/// contributes that prefix; one with none is a PHP `TypeError`.
#[test]
fn test_cli_wasm_mixed_numeric_arithmetic_matches_php() {
    if wasmer_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_mixed_numeric");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function box(mixed $v): mixed { return $v; }
echo box(2) + 5, "\n";
echo box(1.5) + 5, "\n";
echo box(true) + 5, "\n";
echo box(null) + 5, "\n";
echo box("7") + 5, "\n";
echo box("7.0") + 5, "\n";
echo box("7e2") + 5, "\n";
echo box(" 7") + 5, "\n";
echo box("7 ") + 5, "\n";
echo box("007") + 5, "\n";
echo box("+7") + 5, "\n";
echo box("-7") + 5, "\n";
echo box(".5") + 5, "\n";
echo box(9223372036854775807) + 5, "\n";
echo box("9223372036854775808") + 5, "\n";
echo box("7") * 3, "\n";
echo box(10) - box(3), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile mixed numeric arithmetic to WASM");
    assert!(
        output.status.success(),
        "mixed numeric compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let run = Command::new("wasmer")
        .arg("run")
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run mixed numeric arithmetic under Wasmer");
    assert!(
        run.status.success(),
        "mixed numeric arithmetic trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // Every line is php-src 8.5's own output for the same program.
    let expected = concat!(
        "7\n", "6.5\n", "6\n", "5\n", "12\n", "12\n", "705\n", "12\n", "12\n", "12\n",
        "12\n", "-2\n", "5.5\n", "9.2233720368548E+18\n", "9.2233720368548E+18\n",
        "21\n", "7\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);
    assert!(
        run.stderr.is_empty(),
        "well-formed operands must not diagnose: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies a string carrying only a numeric prefix warns, and a non-numeric one is fatal.
#[test]
fn test_cli_wasm_mixed_numeric_string_diagnostics() {
    if wasmer_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_mixed_numeric_diag");

    let leading = dir.join("leading.php");
    fs::write(
        &leading,
        "<?php\nfunction box(mixed $v): mixed { return $v; }\necho box(\"7abc\") + 5, \"\\n\";\n",
    )
    .unwrap();
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&leading)
        .output()
        .expect("failed to compile the leading-numeric fixture");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let run = Command::new("wasmer")
        .arg("run")
        .arg(dir.join("leading.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the leading-numeric fixture");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "12\n");
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("A non-numeric value encountered"),
        "a numeric prefix must warn: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let fatal = dir.join("fatal.php");
    fs::write(
        &fatal,
        "<?php\nfunction box(mixed $v): mixed { return $v; }\necho box(\"abc\") + 5, \"\\n\";\n",
    )
    .unwrap();
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&fatal)
        .output()
        .expect("failed to compile the non-numeric fixture");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let run = Command::new("wasmer")
        .arg("run")
        .arg(dir.join("fatal.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the non-numeric fixture");
    assert_eq!(
        run.status.code(),
        Some(255),
        "a non-numeric operand is an uncaught TypeError: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("Unsupported operand types"),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A nullsafe chain evaluates its arguments exactly once, and only when the chain continues.
///
/// `$none?->leaf?->run(noisy())` must print nothing — the chain short-circuits at the null
/// receiver before `noisy()` is reached — while `$box?->leaf?->run(noisy())` prints its `N`
/// once. The `isset`-shaped probe on `$box->leaf` is `Op::PropInitialized`, which folds to
/// `true` here because the property carries a default.
#[test]
fn test_cli_wasm_nullsafe_chain_evaluates_its_arguments_once() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_nullsafe_chain");
    let php_path = dir.join("main.php");
    fs::write(&php_path, NULLSAFE_CHAIN_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the nullsafe chain to WASM");
    assert!(
        output.status.success(),
        "nullsafe-chain compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the nullsafe chain under Node");
    assert!(
        run.status.success(),
        "the nullsafe chain trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php 8.5.10's own output for the same file.
    assert_eq!(String::from_utf8_lossy(&run.stdout), "x\nNok\n");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies object identity and `is_a()` on `wasm32-wasi` answer exactly what php-src answers.
///
/// Every expected value here was MEASURED against php-src 8.5.10 rather than reasoned about,
/// because php's handle numbering is an implementation detail its documentation does not
/// promise: handles are dense from 1 in allocation order, and a freed one comes back
/// most-recently-freed-first. `unset($b)` then `unset($c)` hands the next two objects `1` then
/// `2` — the reverse of the order they were freed in — which is the observation that pins the
/// reuse discipline as LIFO rather than a counter with a hole in it.
///
/// `is_a()` is asked through a parameter typed as the BASE class on purpose. That is the case a
/// compile-time fold gets wrong: the call site knows only `Base`, so folding `is_a($x,
/// "Derived")` against the static type would answer `n` for both callers, where php answers by
/// the class the object actually carries.
///
/// The churn loop is the one assertion that is about the POOL rather than about php: ten
/// thousand objects, one live at a time, must keep answering the SAME handle. A slot that
/// `__rt_decref_object` forgot to hand back would climb by one per iteration instead, and would
/// also leave every later lookup scanning ten thousand dead entries — a leak that shows up as a
/// wrong number rather than as a crash, which is why the count is asserted and not just the
/// shape. php-src answers 44 here too, which is the check that the number is php's and not this
/// pool's own arithmetic.
///
/// The last line of the first half is the reason the two halves share one program. The handle pool deliberately
/// does NOT live in the object header, so nothing about `get_class`, `instanceof` or virtual
/// dispatch should change when it is switched on — and those three read the very word a
/// header-resident handle would have had to share.
#[test]
fn test_cli_wasm_object_identity_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_object_identity");
    let php_path = dir.join("main.php");
    let source = r#"<?php
interface Shape { public function area(): int; }
class Base implements Shape {
    public function area(): int { return 1; }
}
class Derived extends Base {
    public function area(): int { return 2; }
}

$a = new Base();
$b = new Base();
echo "a=", spl_object_id($a), " b=", spl_object_id($b), "\n";

unset($a);
$c = new Derived();
echo "c=", spl_object_id($c), "\n";
unset($b);
unset($c);
$d = new Base();
$e = new Base();
echo "d=", spl_object_id($d), " e=", spl_object_id($e), "\n";

function ask(Base $x): string {
    return (is_a($x, "Derived") ? "y" : "n")
        . (is_a($x, "Base") ? "y" : "n")
        . (is_a($x, "Shape") ? "y" : "n")
        . (is_a($x, "Nope") ? "y" : "n");
}
echo ask(new Base()), "\n";
echo ask(new Derived()), "\n";

$f = new Derived();
echo is_a($f, "derived") ? "y" : "n", is_a($f, "\\Derived") ? "y" : "n", "\n";

echo get_class($f), " ", ($f instanceof Shape ? "y" : "n"), " ", $f->area(), "\n";

// Past the pool's first allocation, so the growth path is walked rather than assumed: it holds
// sixteen slots and doubles, and these are all live at once.
$many = [];
for ($i = 0; $i < 40; $i++) { $many[] = new Base(); }
echo "grown=", spl_object_id($many[0]), ",", spl_object_id($many[39]), "\n";

// Ten thousand objects, one live at a time, with 43 still live from above. Each gets the
// first free slot, 44, and gives it straight back, so the answer is 44 every time. A slot
// that was never returned would climb to 10043 instead — and would leave every later lookup
// scanning ten thousand dead entries.
$last = 0;
for ($i = 0; $i < 10000; $i++) {
    $o = new Base();
    $last = spl_object_id($o);
    unset($o);
}
echo "churn=", $last, "\n";
"#;
    fs::write(&php_path, source).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the object-identity probe");
    assert!(
        output.status.success(),
        "object-identity probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the object-identity probe under Node");
    let expected = concat!(
        "a=1 b=2\n",
        "c=1\n",              // the handle `$a` gave up
        "d=1 e=2\n",          // freed 2 then 1; reused 1 then 2 — LIFO
        "nyyn\n",             // a Base is not a Derived
        "yyyn\n",             // a Derived is, asked through a Base-typed parameter
        "yy\n",               // the name matches case-insensitively, with or without the `\`
        "Derived y 2\n",      // the class-id readers are unaffected by the pool
        "grown=4,43\n",       // 40 more objects past the pool's first sixteen slots
        "churn=44\n",         // one free slot, handed out and back 10000 times
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    // php-src is the reference for every one of those lines, not this test's own expectation.
    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and the wasm module disagree about object identity"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// A read through a missing nullable array warns and continues; a coalescing read of a missing
/// list element stays silent.
///
/// Reaches `warn` and `array_get_silent`. php-src's CLI prints the warning on stdout and this
/// backend prints it on stderr, so the streams are checked separately.
#[test]
fn test_cli_wasm_offset_on_null_warning_and_silent_read_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_warn");
    let source = r#"<?php
function arr(int $k): ?array { return $k > 5 ? [1] : null; }
$k = $argc;
echo arr($k)[0];
echo "|";
$l = [1, 2];
echo $l[7] ?? "e", "\n";
"#;
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "warn.php",
        source,
        // The warning comes from the shared boxed-null read, which emits no `warn` of its own.
        &[Op::ArrayGetSilent],
        &[],
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stdout, "|e\n");
    assert_eq!(stderr, "Warning: Trying to access array offset on null\n");
    if let Some(php) = wasm_inventory_php_stdout(&dir, "warn.php") {
        assert!(
            php.contains("Warning: Trying to access array offset on null in ")
                && php.ends_with("|e\n"),
            "php -n disagrees: {php}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Output buffering matches php: capture, nesting, status, discard, handlers and chunking.
///
/// The chunked case is the one that pins the auto-flush: `{12345678}{tail}` is two handler
/// runs, and a buffer that only flushed at the end would answer `{12345678tail}` — a single
/// wrong line that no other case in this file would catch.
#[test]
fn test_cli_wasm_output_buffering_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_ob");
    let php_path = dir.join("main.php");
    fs::write(&php_path, OUTPUT_BUFFERING_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the output buffering to WASM");
    assert!(
        output.status.success(),
        "output-buffering compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the output buffering under Node");
    assert!(
        run.status.success(),
        "output buffering trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "HELLO\n",
            "outer:inner\n",
            "1234567\n",
            "handler=default output handler used=7\n",
            "discarded\n",
            "HANDLED\n",
            "{12345678}{tail}\n",
        ),
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `parse_url` reproduces php-src over the shared fixture corpus, under Node.
///
/// The corpus is `tests/fixtures/parse_url_cases.json`, the same one the Magician scanner is
/// held to, rendered so that a MISSING component and a PRESENT-BUT-EMPTY one cannot collapse
/// into each other — the distinction the whole builtin turns on. It pins the answers a
/// textbook URL splitter gets wrong: `http://host: 80` keeps port 80 because php tolerates
/// whitespace inside the authority, `http://h:0/` really does report port ZERO, `[::1]`
/// keeps its brackets AND its inner colons, `mailto:user@example.com` is a scheme plus a
/// PATH with no host, `//example.com:80/path` is scheme-relative, a bare `scheme:` parses to
/// nothing but a scheme, `#frag?still-frag` keeps the `?` inside the fragment because the
/// fragment is split off FIRST, and control bytes become `_`. Five inputs are `false`.
#[test]
fn test_cli_wasm_parse_url_matches_php_fixture_corpus() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_parse_url");
    let php_path = dir.join("main.php");
    fs::write(&php_path, PARSE_URL_CORPUS).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the parse_url corpus to WASM");
    assert!(
        output.status.success(),
        "parse_url compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the parse_url corpus under Node");
    assert!(
        run.status.success(),
        "parse_url trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "scheme=<https> host=<example.com> port=<8080> user=<user> pass=<pass> path=</path/to> query=<query=1&x=2> fragment=<frag> \n",
            "scheme=<http> host=<example.com> \n",
            "scheme=<http> host=<example.com> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "scheme=<http> host=<host> port=<80> \n",
            "FALSE\n",
            "FALSE\n",
            "host=<example.com> path=</path> \n",
            "path=</just/path> query=<q=1> fragment=<f> \n",
            "query=<query=1> \n",
            "fragment=<frag> \n",
            "path=<> \n",
            "FALSE\n",
            "FALSE\n",
            "scheme=<http> host=<example.com> port=<0> \n",
            "scheme=<http> host=<[::1]> port=<8080> path=</path> \n",
            "scheme=<http> host=<host> user=<> pass=<pass> \n",
            "scheme=<http> host=<example.com> fragment=<> \n",
            "scheme=<http> host=<example.com> path=</path> query=<q> \n",
            "FALSE\n",
            "FALSE\n",
            "scheme=<mailto> path=<user@example.com> \n",
            "host=<example.com> port=<80> path=</path> \n",
            "scheme=<scheme> \n",
            "path=<user@host/path> \n",
            "scheme=<http> host=<host> user=<user> \n",
            "scheme=<http> host=<host> query=<> \n",
            "scheme=<http> host=<host> path=</path> fragment=<frag?still-frag> \n",
            "scheme=<http> host=<ho_st> path=</p_ath> \n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the pattern engine answers what php-src answers, case by case, under Node.
///
/// `preg_match` on this target is a SUBSET of PCRE compiled when the module is built, run by
/// a backtracking VM written in WAT. A subset is only honest if two things hold, and this test
/// is one of them: everything inside the subset must agree with php exactly. The other half —
/// that everything outside it is refused by NAME at compile time — is
/// `codegen_wasm::regex::tests::unimplemented_constructs_are_refused_by_name`.
///
/// Every expectation below was MEASURED against php-src 8.5.10 rather than reasoned about,
/// and the table covers each rule the engine had to get right: `$` before a trailing newline
/// but not before an inner one, `\z` refusing even the trailing one, `.` stopping at a newline
/// until `s`, `^` per-line only under `m`, `\b` at both ends of the subject, a lazy quantifier
/// preferring the shortest match, `{n,}` requiring n and not n+1, a `]` first in a class being
/// a literal, and case folding reaching both literals and ranges.
///
/// The last block is the one a fuzz found. A loop whose body can match NOTHING — `(?:a?)*` —
/// returns to its own head at the same offset, and without a progress check the VM does that
/// until its step budget runs out and then answers 0, taking the alternatives that would have
/// matched with it. Fifteen of four hundred random patterns hit it; the differential now runs
/// clean at fifteen hundred.
#[test]
fn test_cli_wasm_preg_match_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_preg");
    let php_path = dir.join("main.php");
    fs::write(&php_path, PREG_PROBE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the preg probe");
    assert!(
        output.status.success(),
        "preg probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the preg probe under Node");
    let expected = concat!(
            "0=1\n",
            "1=0\n",
            "2=0\n",
            "3=1\n",
            "4=1\n",
            "5=0\n",
            "6=1\n",
            "7=0\n",
            "8=1\n",
            "9=0\n",
            "10=1\n",
            "11=1\n",
            "12=0\n",
            "13=1\n",
            "14=1\n",
            "15=0\n",
            "16=1\n",
            "17=0\n",
            "18=1\n",
            "19=0\n",
            "20=1\n",
            "21=1\n",
            "22=1\n",
            "23=0\n",
            "24=1\n",
            "25=1\n",
            "26=0\n",
            "27=1\n",
            "28=1\n",
            "29=0\n",
            "30=1\n",
            "31=1\n",
            "32=1\n",
            "33=1\n",
            "34=1\n",
            "35=0\n",
            "36=1\n",
            "37=1\n",
            "38=1\n",
            "39=0\n",
            "40=1\n",
            "41=0\n",
            "42=1\n",
            "43=0\n",
            "44=1\n",
            "45=1\n",
            "46=1\n",
            "47=1\n",
            "48=1\n",
            "49=1\n",
            "50=1\n",
            "51=0\n",
            "52=1\n",
            "53=0\n",
            "54=1\n",
            "55=1\n",
            "56=1\n",
            "57=0\n",
            "58=1\n",
            "59=1\n",
            "60=1\n",
            "61=1\n",
            "62=1\n",
            "63=1\n",
            "64=1\n",
            "65=1\n",
            "66=1\n",
            "67=1\n",
            "68=1\n",
            "69=0\n",
            "70=1\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    // php-src is the reference, not this test's own expectation.
    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and the pattern VM disagree"
        );
    }

    // A pattern the engine does not implement is a COMPILE error naming the construct, which
    // is the whole basis on which a partial engine is safe to ship.
    for (pattern, named) in [
        (r"/(a)\1/", "backreference"),
        (r"/(?=a)/", "lookahead"),
        (r"/\p{L}/", "unicode property"),
        (r"/a*+/", "possessive"),
        (r"/abc/u", "UTF-8"),
    ] {
        fs::write(
            &php_path,
            format!("<?php\necho preg_match('{pattern}', \"x\");\n"),
        )
        .unwrap();
        let output = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&php_path)
            .output()
            .expect("failed to run the refusal probe");
        assert!(!output.status.success(), "{pattern} must be refused");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(named),
            "{pattern} was refused without naming {named:?}: {stderr}"
        );
    }

    // And `$matches`, whose absence a program could not otherwise detect.
    fs::write(
        &php_path,
        "<?php\n$m = [];\necho preg_match('/a/', \"a\", $m);\n",
    )
    .unwrap();
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to run the $matches probe");
    assert!(!output.status.success(), "$matches must be refused");
    assert!(String::from_utf8_lossy(&output.stderr).contains("$matches"));

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `print_r` on wasm32-wasi renders php's exact bytes in both modes.
///
/// The fixture is the corpus example's own shape — a hash holding a string, an int,
/// and a nested indexed array — and the expected bytes are `php -n`'s, measured on
/// php-src 8.5.6: capture mode answers the 151-byte rendering (nested parens
/// indented by 8, entries by 12, a blank line after the nested close), and echo
/// mode writes the same text and answers true.
#[test]
fn test_cli_wasm_print_r_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_print_r");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
$data = [
    "name" => "elephc",
    "version" => 1,
    "features" => ["codegen", "optimizer"],
];
$rendered = print_r($data, true);
echo "captured " . strlen($rendered) . " bytes:\n";
echo $rendered;
$ok = print_r($data);
echo "echo mode returned: ";
echo $ok ? "true\n" : "false\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile print_r to WASM");
    assert!(
        output.status.success(),
        "print_r failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run print_r under Node");
    let rendered = "Array\n(\n    [name] => elephc\n    [version] => 1\n    [features] => Array\n        (\n            [0] => codegen\n            [1] => optimizer\n        )\n\n)\n";
    let expected = format!(
        "captured {} bytes:\n{rendered}{rendered}echo mode returned: true\n",
        rendered.len()
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        expected,
        "php -n's own bytes ({})",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `printf` writes the formatted bytes and answers their COUNT.
///
/// It is `sprintf` plus one write, and shares the same builder, so the interesting part is the
/// return value: PHP answers the number of BYTES, not characters, which `printf("h\xc3\xa9")`
/// pins at 3 rather than 2.
#[test]
fn test_cli_wasm_printf_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_printf");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function p(int $n, string $s, float $x): void {
    $a = printf("%d-%s|%.2f\n", $n, $s, $x);
    echo "ret=", $a, "\n";
}
p(42, "ab", 1.5); p(-7, "", 2.675);
$b = printf("literal\n"); echo "ret=", $b, "\n";
$c = printf(""); echo "ret=", $c, "\n";
$d = printf("h\xc3\xa9"); echo "|ret=", $d, "\n";
$e = printf("%05d|%-5s|%+.1f\n", 7, "x", -2.25); echo "ret=", $e, "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile printf to WASM");
    assert!(
        output.status.success(),
        "printf compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run printf under Node");
    assert!(
        run.status.success(),
        "printf trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "42-ab|1.50\n",
            "ret=11\n",
            "-7-|2.67\n",
            "ret=9\n",
            "literal\n",
            "ret=8\n",
            "ret=0\n",
            "hé|ret=3\n",
            "00007|x    |-2.2\n",
            "ret=17\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `function_exists` over a literal name and `ob_start` are the builtins whose lowering records
/// the call site's strictness profile (`RuntimeCallTarget::ProfiledFunction`); both produce
/// php-src's answers on WASM.
#[test]
fn test_cli_wasm_profiled_runtime_functions_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_profiled");
    wasm_inventory_expect_php_output(
        &dir,
        "profiled.php",
        r#"<?php
function helper() { return 1; }
echo function_exists("helper") ? "Y" : "N", function_exists("nope_fn") ? "Y" : "N", "\n";
ob_start();
echo "buf";
$s = ob_get_clean();
echo strtoupper($s), "\n";
"#,
        &[],
        &[],
        "YN\nBUF\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `unset($obj->typed)`, which a fixed slot cannot express and so MARKS instead.
///
/// php removes the property. This target writes the native backend's own uninitialized sentinel
/// into the slot's second word — the one that otherwise holds a tag, a string LENGTH or a container
/// tag, none of which can equal `PHP_INT_MAX - 2`. Three sites then have to agree about that word:
/// the unset writes it, `isset()` reads it instead of folding to a constant, and a READ of the slot
/// raises php's `Error`.
///
/// The first probe walks every slot shape through set → unset → set, because the marker has to
/// survive a write of each width and be cleared by it: the tagged pair writes only four bytes of
/// that word, so the store widens to eight or half a marker would be left for `isset` to find. It
/// also pins what must NOT change — a second object's slot, and a repeated `unset` being a no-op.
///
/// The second pins the raise, which is CATCHABLE and carries php's own sentence naming the class
/// and property. What it inherits is this target's existing limit on an UNCAUGHT throw: the fatal
/// reads `PHP Fatal error: Uncaught exception` with no class or message, where native prints the
/// sentence — the same gap a hand-written `throw` has here, not a new one.
#[test]
fn test_cli_wasm_prop_unset_matches_php() {
    for (label, source, expected) in [
        ("shapes", PROP_UNSET_SOURCE, PROP_UNSET_EXPECTED),
        ("caught", PROP_UNSET_CAUGHT_SOURCE, PROP_UNSET_CAUGHT_EXPECTED),
    ] {
        if node_missing_skips_test() {
            return;
        }

        let dir = make_cli_test_dir(&format!("elephc_cli_wasm_prop_unset_{label}"));
        let php_path = dir.join("main.php");
        fs::write(&php_path, source).unwrap();

        let output = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&php_path)
            .output()
            .expect("failed to compile the prop_unset probe");
        assert!(
            output.status.success(),
            "{label}: compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let runner = dir.join("run.mjs");
        fs::write(
            &runner,
            r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
        )
        .unwrap();

        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join("main.wasm"))
            .current_dir(&dir)
            .output()
            .expect("failed to run the prop_unset probe under Node");
        assert!(
            run.status.success(),
            "{label}: the probe trapped: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "{label}");
        // Neither `unset` nor the `isset` reading its marker emits a diagnostic in php.
        assert_eq!(
            String::from_utf8_lossy(&run.stderr),
            "",
            "{label}: no diagnostic belongs here"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

/// Verifies the carried protocol registry answers what php-src answers.
///
/// This target cannot READ `/etc/protocols`: a WASI module reaches only what the host
/// preopens, and an absolute path outside a preopen cannot be opened at all. So the registry
/// is carried in the module, and the question this test settles is whether carrying it gives
/// php's answers rather than approximately php's.
///
/// The cases are the ones that carry a rule, each measured on php-src 8.5.10:
///
/// - `tcp` and `TCP` are both 6 and `Tcp` is false, so lookup matches the canonical name or an
///   alias, byte for byte, with no case folding anywhere.
/// - `getprotobynumber(6)` is `tcp`, never the `TCP` alias: the answer is the row's first field.
/// - `getprotobyname("ip")` is `0`, which is `== false` but not `=== false`. That is the whole
///   reason the result is a boxed union rather than a bare int, and a program that writes
///   `=== false` — as `examples/protocols` does — can tell them apart only if it stays boxed.
///   The LOOSE form is not asked here: `$boxed == false` is a comparison this target does not
///   lower yet ("loose comparison of Heap(Mixed)/Mixed against I64/Bool"), which no example
///   reaches and which is not this family's to fix.
/// - 2 and 255 bracket the registry's gaps: `getprotobynumber(2)` is `igmp` and 255 is
///   unassigned, so a number in range is not automatically a hit.
///
/// The exhaustive form of this check — all 282 spellings and every number from -2 to 257 —
/// was run against php-src when the table was built and agreed on all 542. This test keeps
/// the rules rather than the table, because a table diff belongs to the generator.
#[test]
fn test_cli_wasm_protocol_registry_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_protocols");
    let php_path = dir.join("main.php");
    let source = r#"<?php
function show($v) { return $v === false ? "F" : (string) $v; }

echo "tcp=", show(getprotobyname("tcp")), "\n";
echo "TCP=", show(getprotobyname("TCP")), "\n";
echo "Tcp=", show(getprotobyname("Tcp")), "\n";
echo "empty=", show(getprotobyname("")), "\n";
echo "nope=", show(getprotobyname("no_such_protocol")), "\n";

// Zero is an answer, not a failure.
echo "ip=", show(getprotobyname("ip")), "\n";
echo "ip_is_false=", getprotobyname("ip") === false ? "y" : "n", "\n";

echo "n0=", show(getprotobynumber(0)), "\n";
echo "n1=", show(getprotobynumber(1)), "\n";
echo "n2=", show(getprotobynumber(2)), "\n";
echo "n6=", show(getprotobynumber(6)), "\n";
echo "n17=", show(getprotobynumber(17)), "\n";
echo "n255=", show(getprotobynumber(255)), "\n";
echo "n256=", show(getprotobynumber(256)), "\n";
echo "nneg=", show(getprotobynumber(-1)), "\n";
echo "n999=", show(getprotobynumber(999)), "\n";
"#;
    fs::write(&php_path, source).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the protocol probe");
    assert!(
        output.status.success(),
        "protocol probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the protocol probe under Node");
    let expected = concat!(
        "tcp=6\n",
        "TCP=6\n",           // the alias is a key
        "Tcp=F\n",           // but the match is byte-exact, not case-folded
        "empty=F\n",
        "nope=F\n",
        "ip=0\n",
        "ip_is_false=n\n",   // 0 is an answer, and `nope=F` above is the failure
        "n0=ip\n",
        "n1=icmp\n",
        "n2=igmp\n",
        "n6=tcp\n",          // the canonical name, never the `TCP` alias
        "n17=udp\n",
        "n255=F\n",          // in range, but the registry assigns nothing there
        "n256=F\n",
        "nneg=F\n",
        "n999=F\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    // php-src is the reference for every one of those lines, not this test's own expectation.
    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and the carried registry disagree"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `range` over integers, in both directions and at the i64 boundaries.
///
/// Only the two-bound form exists — the front-end rejects every other arity — so the step is
/// always 1 and the DIRECTION comes from the operands: `range(5, 1)` counts down. A single-element
/// range is `range(n, n)`, which is why the count is the span plus one.
///
/// `PHP_INT_MIN`/`PHP_INT_MAX` bounds are here because the span is computed with wrapping
/// arithmetic: a range spanning more than `i64::MAX` elements cannot have its count represented,
/// and asks for a layout the allocator is guaranteed to reject rather than looping forever.
#[test]
fn test_cli_wasm_range_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_range");
    let php_path = dir.join("main.php");
    fs::write(&php_path, RANGE_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the range probe");
    assert!(
        output.status.success(),
        "range compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the range probe under Node");
    assert!(
        run.status.success(),
        "range probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), RANGE_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `readline()` reads one line from stdin WITHOUT its newline, and prints no prompt.
///
/// Both details come from measuring php-src 8.5.6, and both are places the NATIVE backend is
/// wrong — `printf 'Ada\n' | ...` answers `Hello Ada\n!` there, with a `> ` prompt php-src never
/// emits. So this target is checked against php-src directly rather than against native.
///
/// - The newline is not part of the result. Keeping it puts a line break in the middle of
///   `"Hello " . $name . "!"`.
/// - The prompt goes to the terminal in php-src, not to stdout, so with stdout redirected it does
///   not appear at all. Writing it would add bytes php-src never emits.
///
/// The second case is the one that pins the edges: an empty line answers the empty string rather
/// than being skipped, and reading past EOF answers the empty string too. php-src answers `false`
/// at EOF, which the EIR's `Str` result cannot carry — the same dropped-null shape as elsewhere,
/// not a choice made in the lowering.
///
/// This needed a `fd_read` import, which no WASM module carried before: the backend had no stdin
/// path at all. Bytes land in the legacy concat reservation, dead space kept only so static-data
/// offsets stay stable. Unblocks `examples/readline`.
#[test]
fn test_cli_wasm_readline_reads_a_line_without_its_newline() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_readline");

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    // Every expected string below is php-src 8.5.6's own answer for the same program and stdin.
    for (name, source, stdin, expected) in [
        (
            "prompt.php",
            "<?php\n$name = readline(\"> \");\necho \"Hello \" . $name . \"!\\n\";\n",
            "Ada\n",
            "Hello Ada!\n",
        ),
        (
            "edges.php",
            "<?php\n$a = readline(\"\");\n$b = readline(\"\");\n$c = readline(\"\");\n$d = readline(\"\");\necho \"[\", $a, \"][\", $b, \"][\", $c, \"][\", $d, \"]\\n\";\necho strlen($a), \",\", strlen($b), \",\", strlen($c), \",\", strlen($d), \"\\n\";\n",
            "one\n\nthree\n",
            "[one][][three][]\n3,0,5,0\n",
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, source).unwrap();
        let built = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&path)
            .output()
            .expect("failed to compile the readline case");
        assert!(
            built.status.success(),
            "{name} must compile: {}",
            String::from_utf8_lossy(&built.stderr)
        );

        let stdin_path = dir.join(format!("{name}.in"));
        fs::write(&stdin_path, stdin).unwrap();
        let input = fs::File::open(&stdin_path).unwrap();
        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join(name.replace(".php", ".wasm")))
            .stdin(input)
            .current_dir(&dir)
            .output()
            .expect("failed to run the readline case under Node");
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            expected,
            "{name}: php-src's own answer ({})",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the WASM readline history family against the answers the native bridge
/// measures, plus the honest refusals this target makes.
///
/// The history store is one module-global indexed string array: `add` persists the line
/// and copy-on-write splits a shared store, so a list handed out earlier keeps its own
/// entries (php's array value semantics) and survives a later `clear`. `read`/`write`
/// round-trip a real file through the preopened directory — empty lines in the file are
/// skipped on read, and the written file carries one line per entry with a trailing
/// newline. `readline_info` answers the fixed values the native bridge measures with no
/// line being edited, case-insensitively, and null for an unknown key.
///
/// The refusals are pinned too: the callback API stays undefined, the two-argument
/// (setter) form of `readline_info` is refused by arity, and a dynamic call the EIR
/// interception cannot see throws out of the stub body instead of silently misbehaving.
/// A null filename answers false (there is no default `~/.history` to resolve on this
/// target) — the one place this test deliberately does not match the native bridge.
///
/// The unused-result `readline()` calls pin the optimizer rule: a discarded readline()
/// must still consume its line, so the third read answers the third line, not the first.
#[test]
fn test_cli_wasm_readline_history_matches_the_native_bridge() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_readline_history");

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    // Every expected string below was measured against the native bridge (and php-src
    // where it has the extension) before being written here.
    for (name, source, stdin, expected) in [
        (
            "history.php",
            r#"<?php
function b($v) { return $v ? 'true' : 'false'; }
function s($v) { return is_string($v) ? "'$v'" : (is_null($v) ? 'null' : (is_bool($v) ? b($v) : (string)$v)); }
echo b(readline_add_history('one')), "\n";
echo b(readline_add_history('')), "\n";
$a = readline_list_history();
readline_add_history('two');
echo "snapshot:", implode(',', $a), "|live:", implode(',', readline_list_history()), "\n";
echo b(readline_clear_history()), "\n";
echo "after-clear snapshot:", implode(',', $a), "|live count:", count(readline_list_history()), "\n";
echo s(readline_info('library_version')), "\n";
echo s(readline_info('LIBRARY_VERSION')), "\n";
echo s(readline_info('readline_name')), "\n";
echo s(readline_info('point')), "\n";
echo s(readline_info('completion_suppress_append')), "\n";
echo s(readline_info('completion_append_character')), "\n";
echo s(readline_info('nope')), "\n";
$info = readline_info();
echo "info count:", count($info), "\n";
function cb($w, $s2) { return []; }
echo b(readline_completion_function('cb')), "\n";
"#,
            "",
            "true\ntrue\nsnapshot:one,|live:one,,two\ntrue\nafter-clear snapshot:one,|live count:0\n'8.3'\n'8.3'\n'other'\n0\nfalse\n' '\nnull\ninfo count:14\ntrue\n",
        ),
        (
            "files.php",
            r#"<?php
function b($v) { return $v ? 'true' : 'false'; }
file_put_contents('hist.txt', "l1\nl2\n\nl3\n");
echo b(readline_read_history('hist.txt')), "\n";
echo implode(',', readline_list_history()), "\n";
echo b(readline_read_history('missing.txt')), "\n";
echo b(readline_read_history('')), "\n";
echo b(readline_read_history(null)), "\n";
echo b(readline_write_history('out.txt')), "\n";
echo "file:[", file_get_contents('out.txt'), "]\n";
echo b(readline_write_history(null)), "\n";
"#,
            "",
            "true\nl1,l2,l3\nfalse\nfalse\nfalse\ntrue\nfile:[l1\nl2\nl3\n]\nfalse\n",
        ),
        (
            "dynamic.php",
            r#"<?php
$f = 'readline_add_history';
try { $f('x'); echo "no-throw\n"; } catch (\Exception $e) { echo "caught: ", $e->getMessage(), "\n"; }
"#,
            "",
            "caught: readline_add_history() dynamic calls are not supported on wasm32-wasi: x\n",
        ),
        (
            "statements.php",
            r#"<?php
readline("a");
readline("b");
$third = readline("c");
echo "third=[$third]\n";
"#,
            "line1\nline2\nline3\n",
            "third=[line3]\n",
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, source).unwrap();
        let built = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&path)
            .output()
            .expect("failed to compile the readline history case");
        assert!(
            built.status.success(),
            "{name} must compile: {}",
            String::from_utf8_lossy(&built.stderr)
        );

        let stdin_path = dir.join(format!("{name}.in"));
        fs::write(&stdin_path, stdin).unwrap();
        let input = fs::File::open(&stdin_path).unwrap();
        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join(name.replace(".php", ".wasm")))
            .stdin(input)
            .current_dir(&dir)
            .output()
            .expect("failed to run the readline history case under Node");
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            expected,
            "{name}: the native bridge's answer ({})",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    // The honest refusals: each of these must FAIL to compile.
    for (name, source, expected_error) in [
        (
            "callback_api.php",
            "<?php\nreadline_callback_handler_install('> ', function($line) {});\n",
            "Undefined function: readline_callback_handler_install",
        ),
        (
            "info_setter.php",
            "<?php\nreadline_info('point', 5);\n",
            "expects 0 to 1 arguments, got 2",
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, source).unwrap();
        let built = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&path)
            .output()
            .expect("failed to invoke elephc on the refusal case");
        assert!(
            !built.status.success(),
            "{name} must be refused, but it compiled"
        );
        let stderr = String::from_utf8_lossy(&built.stderr);
        assert!(
            stderr.contains(expected_error),
            "{name} must refuse with {expected_error:?}, got: {stderr}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the null-byte guards on filesystem builtins answer like php-src.
///
/// `StrNulGuard` is the throwing form: `file_get_contents` on a path containing a NUL byte
/// raises php's own `ValueError`, catchable with php's exact sentence, and the same raise
/// takes the shared fatal path when no clause matches. This target's uncaught diagnostic is
/// the class and message without php's `in <file> on line <n>` suffix and stack trace — the
/// same limit every uncaught raise on this target carries, not a new one. `StrNulToEmpty` is
/// the read-only sibling: `file_exists` answers `false` for a NUL path instead of raising,
/// which is what php does. A clean path still round-trips a real file through the preopened
/// directory, so the guards are pinned as guards and not as a blanket refusal.
#[test]
fn test_cli_wasm_str_nul_guards_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_str_nul_guards");

    // php-src 8.5.10's own bytes for the catchable program, measured before being written
    // here. The ops list pins that this program's own EIR emits both guards.
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "catchable.php",
        r#"<?php
$path = "no" . "\0" . "pe.txt";
try {
    $r = file_get_contents($path);
    echo "get:", is_string($r) ? "string" : "false", "\n";
} catch (\ValueError $e) {
    echo "caught ValueError: ", $e->getMessage(), "\n";
}
echo "exists:", file_exists($path) ? "1" : "0", "\n";
$clean = "real.txt";
file_put_contents($clean, "data");
echo "clean get:", file_get_contents($clean), "\n";
echo "clean exists:", file_exists($clean) ? "1" : "0", "\n";
unlink($clean);
"#,
        &[Op::StrNulGuard, Op::StrNulToEmpty],
        &[],
    );
    assert_eq!(code, Some(0), "the caught ValueError still killed the program: {stderr}");
    assert_eq!(
        stdout,
        "caught ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes\nexists:0\nclean get:data\nclean exists:1\n",
    );
    assert_eq!(stderr, "", "no diagnostic belongs on the catchable path");

    // The same raise with no matching clause takes the shared fatal path: php's class and
    // message on stderr, a non-zero exit, and no stdout.
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "uncaught.php",
        "<?php\nfile_get_contents(\"a\\0b\");\necho \"unreachable\\n\";\n",
        &[Op::StrNulGuard],
        &[],
    );
    assert_eq!(code, Some(255), "the uncaught raise must exit non-zero: {stderr}");
    assert_eq!(stdout, "", "no stdout belongs here");
    assert_eq!(
        stderr,
        "PHP Fatal error: Uncaught ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes\n",
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the `(array)` cast of a `stdClass` and `get_object_vars()` answer like php-src.
///
/// Both project the object's properties into a fresh `array<string, mixed>` through the same
/// `__rt_object_vars` walk: insertion order, plain property names, canonical numeric names
/// filed as INTEGER keys ("0" and "-5" become int keys where "01" stays a string), and php's
/// value semantics — mutating the object after the projection leaves the array already taken
/// unchanged. The walk unboxes each stored cell so the entries carry the value inline the way
/// every array reader expects, null included: `is_null` of a projected null property answers
/// true, which the dyn-prop store itself now boxes under the null tag rather than as an
/// integer sentinel.
#[test]
fn test_cli_wasm_object_cast_and_object_vars_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_object_cast");

    // php-src 8.5.10's own bytes for this program, measured before being written here.
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "cast.php",
        r#"<?php
$o = new stdClass();
$o->zeta = "last";
$o->alpha = 42;
$o->mid = true;
$o->nothing = null;
$a = (array) $o;
echo "keys:", implode(",", array_keys($a)), "\n";
echo "vals:", $a["zeta"], ",", $a["alpha"], ",", ($a["mid"] ? "T" : "F"), ",", (is_null($a["nothing"]) ? "null" : "?"), "\n";
$o->alpha = 777;
$o->later = "obj";
echo "arr-alpha:", $a["alpha"], " arr-later:", (isset($a["later"]) ? "set" : "unset"), "\n";
$n = (object) [0 => "zero", "1" => "one", "01" => "zeroone", "-5" => "neg"];
$na = (array) $n;
$keys = array_keys($na);
echo "k0:", gettype($keys[0]), ":", $keys[0], " k1:", gettype($keys[1]), ":", $keys[1], " k2:", gettype($keys[2]), ":", $keys[2], " k3:", gettype($keys[3]), ":", $keys[3], "\n";
echo "nvals:", $na[0], ",", $na[1], ",", $na["01"], ",", $na[-5], "\n";
$e = new stdClass();
echo "empty:", count((array) $e), "\n";
$g = get_object_vars($o);
echo "gov:", $g["zeta"], ",", $g["alpha"], ",", (is_null($g["nothing"]) ? "null" : "?"), "\n";
"#,
        &[Op::Cast],
        &[],
    );
    assert_eq!(code, Some(0), "the projection trapped: {stderr}");
    assert_eq!(
        stdout,
        "keys:zeta,alpha,mid,nothing\nvals:last,42,T,null\narr-alpha:42 arr-later:unset\nk0:integer:0 k1:integer:1 k2:string:01 k3:integer:-5\nnvals:zero,one,zeroone,neg\nempty:0\ngov:last,777,null\n",
    );
    assert_eq!(stderr, "", "no diagnostic belongs here");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the float classification predicates and the IEEE float pairs answer like php-src.
///
/// `is_nan`/`is_infinite`/`is_finite` are WebAssembly's own f64 comparisons: NaN is the one
/// value unequal to itself, |x| == inf catches both infinities, and |x| < inf is true exactly
/// for the finite values. `fdiv` is `f64.div` — IEEE division answers INF/NAN where php's `/`
/// would raise. `fmod` is `a - trunc(a / b) * b`, which gives the remainder the dividend's
/// sign, with the measured guard that a finite dividend over an infinite divisor answers the
/// dividend itself (`fmod(5, INF)` is 5, where the naive formula's `0 * inf` would answer
/// NaN). `max`/`min` over two floats compare with f64 ordering. NaN results are asserted
/// through `is_nan` rather than echoed: echoing a NaN carries a diagnostic this target does
/// not reproduce, a separate gap this test does not exercise.
#[test]
fn test_cli_wasm_float_classification_and_ieee_pairs_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_float_math");

    // php-src 8.5.10's own bytes for this program, measured before being written here.
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "math.php",
        r#"<?php
$vals = [0.0, 1.5, -2.5, INF, -INF, NAN, 1e308, 5e-324];
foreach ($vals as $v) {
    echo "nan=", (is_nan($v)?1:0), " inf=", (is_infinite($v)?1:0), " fin=", (is_finite($v)?1:0), "\n";
}
echo "fdiv(10,3)=", fdiv(10, 3), "\n";
echo "fdiv(1,0)=", fdiv(1, 0), "\n";
echo "fdiv(-1,0)=", fdiv(-1, 0), "\n";
echo "fdiv(0,0)=", (is_nan(fdiv(0, 0)) ? "nan" : "?"), "\n";
echo "fdiv(INF,INF)=", (is_nan(fdiv(INF, INF)) ? "nan" : "?"), "\n";
echo "fmod(10.5,3.2)=", fmod(10.5, 3.2), "\n";
echo "fmod(-10.5,3.2)=", fmod(-10.5, 3.2), "\n";
echo "fmod(10.5,-3.2)=", fmod(10.5, -3.2), "\n";
echo "fmod(-10.5,-3.2)=", fmod(-10.5, -3.2), "\n";
echo "fmod(5,0)=", (is_nan(fmod(5, 0)) ? "nan" : "?"), "\n";
echo "fmod(5,INF)=", fmod(5, INF), "\n";
echo "fmod(-5,INF)=", fmod(-5, INF), "\n";
echo "fmod(5,-INF)=", fmod(5, -INF), "\n";
echo "fmod(INF,2)=", (is_nan(fmod(INF, 2)) ? "nan" : "?"), "\n";
echo "fmod(INF,INF)=", (is_nan(fmod(INF, INF)) ? "nan" : "?"), "\n";
echo "fmod(0,INF)=", fmod(0, INF), "\n";
echo "fmod(NAN,2)=", (is_nan(fmod(NAN, 2)) ? "nan" : "?"), "\n";
echo "max(1.5,2.5)=", max(1.5, 2.5), "\n";
echo "min(1.5,2.5)=", min(1.5, 2.5), "\n";
echo "max(-1.5,-2.5)=", max(-1.5, -2.5), "\n";
echo "min(-1.5,-2.5)=", min(-1.5, -2.5), "\n";
echo "max(3,7)=", max(3, 7), "\n";
echo "min(3,7)=", min(3, 7), "\n";
"#,
        &[],
        &[],
    );
    assert_eq!(code, Some(0), "the float math probe trapped: {stderr}");
    assert_eq!(
        stdout,
        "nan=0 inf=0 fin=1\nnan=0 inf=0 fin=1\nnan=0 inf=0 fin=1\nnan=0 inf=1 fin=0\nnan=0 inf=1 fin=0\nnan=1 inf=0 fin=0\nnan=0 inf=0 fin=1\nnan=0 inf=0 fin=1\nfdiv(10,3)=3.3333333333333\nfdiv(1,0)=INF\nfdiv(-1,0)=-INF\nfdiv(0,0)=nan\nfdiv(INF,INF)=nan\nfmod(10.5,3.2)=0.9\nfmod(-10.5,3.2)=-0.9\nfmod(10.5,-3.2)=0.9\nfmod(-10.5,-3.2)=-0.9\nfmod(5,0)=nan\nfmod(5,INF)=5\nfmod(-5,INF)=-5\nfmod(5,-INF)=5\nfmod(INF,2)=nan\nfmod(INF,INF)=nan\nfmod(0,INF)=0\nfmod(NAN,2)=nan\nmax(1.5,2.5)=2.5\nmin(1.5,2.5)=1.5\nmax(-1.5,-2.5)=-1.5\nmin(-1.5,-2.5)=-2.5\nmax(3,7)=7\nmin(3,7)=3\n",
    );
    assert_eq!(stderr, "", "no diagnostic belongs here");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `fscanf`'s numeric conversions answer php-src's TYPED fields, byte for byte.
///
/// On this target the front end declares `fscanf` as `array<mixed>` (the native backend keeps
/// `array<string>` and its raw substrings), and each conversion has its own scanner, so the
/// fields arrive as php types them: `%d` an int, `%f`/`%e`/`%g` a float, `%s` a string, and a
/// field the line does not supply a real null cell. Every expectation below is php-src 8.5.10's
/// own output for this program, measured before being written here — including the parts that
/// are easy to get wrong:
///
/// - `%d` ends at the first non-digit (`12abc` scans as 12 and leaves the cursor on the `a`,
///   so `%d%s` over it answers 12 and `abc`), ignores any float-form continuation (`1e3`
///   scans as 1, NOT 1000), and saturates instead of wrapping (`99999999999999999999` answers
///   INT_MAX, its negative INT_MIN) while still walking every digit.
/// - `%f` consumes an exponent ONLY when it is complete (`1e` scans as 1.0 and leaves the
///   cursor on the `e`; `1e5x` scans as 100000.0 and leaves it on the `x`), requires at least
///   one digit (`.` alone, `INF`, `NAN` answer null — php does not scan the inf/nan words
///   here, unlike the (float) cast), and rounds through the same correctly-rounded strtod the
///   cast uses, so 25 significant digits land on the same bits.
/// - A conversion that matches nothing STOPS the line: php answers null for it and for every
///   field after it without trying them (`abc 12` over `%d%d` is `[null, null]`), which the
///   `stop-at-fail` probes pin.
/// - Two conversions with no whitespace between them are served, each scanner ending its field
///   where its own syntax ends (`%d%d` over `12 34` answers 12 and 34).
///
/// The two answers the return type cannot express keep their documented stand-ins: end of
/// input (php `false`) and a line with no non-whitespace byte (php `null`) both answer the
/// EMPTY array, falsy in the `while` loop php's own manual writes — shown as `[0]` here,
/// where php itself would hit its `count(null)` TypeError.
#[test]
fn test_cli_wasm_fscanf_numeric_fields_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_fscanf_numeric");

    // php-src 8.5.10's own bytes for this program, measured before being written here; the
    // blank-line, whitespace-only and end-of-input rows are the documented empty-array
    // stand-ins (php answers null/false there, which `show` cannot count).
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "fscanf.php",
        r#"<?php
function show($row) {
    $out = "[" . count($row) . "]";
    foreach ($row as $v) { $out = $out . " <" . $v . ">"; }
    return $out;
}
$f = fopen("php://temp", "r+");
fwrite($f, "42\n"); rewind($f); echo "d-simple => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "-42\n"); rewind($f); echo "d-negative => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "+42\n"); rewind($f); echo "d-plus => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "   42\n"); rewind($f); echo "d-leading-ws => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "12abc\n"); rewind($f); echo "d-trailing-junk => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "12abc\n"); rewind($f); echo "d-then-s => ", show(fscanf($f, "%d%s")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "abc\n"); rewind($f); echo "d-no-match => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "-\n"); rewind($f); echo "d-just-sign => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "99999999999999999999\n"); rewind($f); echo "d-overflow => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "-99999999999999999999\n"); rewind($f); echo "d-overflow-neg => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "12.5\n"); rewind($f); echo "d-float-looking => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1e3\n"); rewind($f); echo "d-exp-looking => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "007\n"); rewind($f); echo "d-zeros => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "9.5\n"); rewind($f); echo "f-simple => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "12\n"); rewind($f); echo "f-int-looking => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "-12.25\n"); rewind($f); echo "f-negative => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1.5e3\n"); rewind($f); echo "f-exp => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1.5E3\n"); rewind($f); echo "f-exp-cap => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "9.5abc\n"); rewind($f); echo "f-trailing-junk => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "abc\n"); rewind($f); echo "f-no-match => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, ".\n"); rewind($f); echo "f-just-dot => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, ".5\n"); rewind($f); echo "f-dot5 => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "5.\n"); rewind($f); echo "f-5dot => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "INF\n"); rewind($f); echo "f-inf => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "NAN\n"); rewind($f); echo "f-nan => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1e\n"); rewind($f); echo "f-e-incomplete => ", show(fscanf($f, "%f%s")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1e5x\n"); rewind($f); echo "f-e-then-s => ", show(fscanf($f, "%f%s")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "5.e3\n"); rewind($f); echo "f-5e3 => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "-0.0\n"); rewind($f); echo "f-neg-zero => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1e999\n"); rewind($f); echo "f-big-exp => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "0.1234567890123456789012345\n"); rewind($f); echo "f-precision => ", show(fscanf($f, "%f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1.5e3\n"); rewind($f); echo "e-simple => ", show(fscanf($f, "%e")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "9.5\n"); rewind($f); echo "g-simple => ", show(fscanf($f, "%g")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "alice 30 9.5\n"); rewind($f); echo "s-d-f => ", show(fscanf($f, "%s %d %f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "alice 30\n"); rewind($f); echo "s-d-f-short => ", show(fscanf($f, "%s %d %f")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "abc 12\n"); rewind($f); echo "stop-at-fail => ", show(fscanf($f, "%d%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1 x 3\n"); rewind($f); echo "stop-at-fail-3 => ", show(fscanf($f, "%d%d%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "1 x 3\n"); rewind($f); echo "mid-fail-s => ", show(fscanf($f, "%d%s%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "12 34\n"); rewind($f); echo "adj-dd => ", show(fscanf($f, "%d%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "\n"); rewind($f); echo "blank-line => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
fwrite($f, "   \n"); rewind($f); echo "ws-only => ", show(fscanf($f, "%s %d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
rewind($f); echo "eof => ", show(fscanf($f, "%d")), "\n"; fclose($f);
$f = fopen("php://temp", "r+");
$n  = fprintf($f, "%s %d %.2f\n", "alice", 30, 9.5);
$n += fprintf($f, "%s %d %.2f\n", "bob", 25, 12.0);
$n += fprintf($f, "%s %d %.2f\n", "carol", 41, 7.25);
echo "wrote $n bytes\n";
rewind($f);
while (($row = fscanf($f, "%s %d %f")) && count($row) === 3) {
    echo "  " . $row[0] . " is " . $row[1] . " (\$" . $row[2] . ")\n";
}
fclose($f);
"#,
        &[],
        &[],
    );
    assert_eq!(code, Some(0), "the fscanf probe trapped: {stderr}");
    assert_eq!(
        stdout,
        concat!(
            "d-simple => [1] <42>\n",
            "d-negative => [1] <-42>\n",
            "d-plus => [1] <42>\n",
            "d-leading-ws => [1] <42>\n",
            "d-trailing-junk => [1] <12>\n",
            "d-then-s => [2] <12> <abc>\n",
            "d-no-match => [1] <>\n",
            "d-just-sign => [1] <>\n",
            "d-overflow => [1] <9223372036854775807>\n",
            "d-overflow-neg => [1] <-9223372036854775808>\n",
            "d-float-looking => [1] <12>\n",
            "d-exp-looking => [1] <1>\n",
            "d-zeros => [1] <7>\n",
            "f-simple => [1] <9.5>\n",
            "f-int-looking => [1] <12>\n",
            "f-negative => [1] <-12.25>\n",
            "f-exp => [1] <1500>\n",
            "f-exp-cap => [1] <1500>\n",
            "f-trailing-junk => [1] <9.5>\n",
            "f-no-match => [1] <>\n",
            "f-just-dot => [1] <>\n",
            "f-dot5 => [1] <0.5>\n",
            "f-5dot => [1] <5>\n",
            "f-inf => [1] <>\n",
            "f-nan => [1] <>\n",
            "f-e-incomplete => [2] <1> <e>\n",
            "f-e-then-s => [2] <100000> <x>\n",
            "f-5e3 => [1] <5000>\n",
            "f-neg-zero => [1] <-0>\n",
            "f-big-exp => [1] <INF>\n",
            "f-precision => [1] <0.12345678901235>\n",
            "e-simple => [1] <1500>\n",
            "g-simple => [1] <9.5>\n",
            "s-d-f => [3] <alice> <30> <9.5>\n",
            "s-d-f-short => [3] <alice> <30> <>\n",
            "stop-at-fail => [2] <> <>\n",
            "stop-at-fail-3 => [3] <1> <> <>\n",
            "mid-fail-s => [3] <1> <x> <3>\n",
            "adj-dd => [2] <12> <34>\n",
            "blank-line => [0]\n",
            "ws-only => [0]\n",
            "eof => [0]\n",
            "wrote 41 bytes\n",
            "  alice is 30 ($9.5)\n",
            "  bob is 25 ($12)\n",
            "  carol is 41 ($7.25)\n",
        )
    );
    assert_eq!(stderr, "", "no diagnostic belongs here");

    let _ = fs::remove_dir_all(&dir);
}


/// Verifies reading an element that is itself an ARRAY (or an object) out of an indexed array.
///
/// The refusal said `element Array(Int) cannot lower into Heap(Array)/Array(Int)`, and the reason
/// was the MISS rather than the hit: every accepted element type had somewhere to put PHP's
/// missing-key null — an int became a tagged scalar, a bool/string/mixed became a Mixed cell — and
/// a raw container pointer appeared to have nowhere. It does: pointer 0, which is the same null
/// the native backend already produces, and which no live array or object can collide with because
/// both are allocated.
///
/// Three things had to become true together, and each one is a case below.
///
/// The getters had to survive a null SOURCE, since a read chained onto a miss now passes one. They
/// were loading the length straight off the pointer, which for 0 reads address 0 — valid linear
/// memory in wasm, so it would have answered from whatever happened to be there instead of
/// trapping. Each one now answers its own miss value for a null array.
///
/// PHP then has TWO diagnostics here and picks between them by looking at the source, not the
/// result — both produce null:
///
/// ```text
///   $a = [[1, 2], [3, 4]];  $b = $a[5];  echo $b[1];
///   php-src: Warning: Undefined array key 5
///            Warning: Trying to access array offset on null
/// ```
///
/// And `is_null` had to stop answering from the static type. Its fallback was `statically
/// non-null`, which is a claim the EIR cannot back: reading a missing element of
/// `array<array<int>>` is typed `array<int>`, the null having been dropped at that boundary, so a
/// pointer that IS 0 reported itself non-null. Testing the pointer cannot be wrong.
///
/// The last case is the one that made the difference between reading memory and reading FREED
/// memory. `__rt_array_get_object` hands the stored pointer back BORROWED, but the EIR types this
/// result `own=owned` and emits a matching `release`. Without a reference of its own that release
/// drops the PARENT's, so `$g[1][0][1]` freed a child its parent still pointed at, while
/// `$x = $g[1]; count($x)` did not — the chained form has no `acquire` to balance it. Measured
/// after adding the incref: 20000 iterations of build-then-read hold at 3 wasm pages, the same as
/// the identical loop without the read, while a loop that deliberately retains every child grows
/// to 32 — so the flat number is a balanced refcount and not a blind measurement.
#[test]
fn test_cli_wasm_reads_a_nested_array_element() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_nested_array_read");

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    // php-src 8.5.6's own answers. Its CLI prints diagnostics to stdout and this backend prints
    // them to stderr, so the two streams are checked separately rather than concatenated.
    for (name, source, expected_out, expected_err) in [
        // The inner array through a local, and the same read chained.
        (
            "local.php",
            "<?php\n$a = [[1, 2], [3, 4]];\n$b = $a[0];\necho $b[1], \"\\n\";\n",
            "2\n",
            "",
        ),
        (
            "chained.php",
            "<?php\n$a = [[1, 2], [3, 4]];\necho $a[0][1], \"\\n\";\n",
            "2\n",
            "",
        ),
        // A miss is null, and says so.
        (
            "miss.php",
            "<?php\n$a = [[1, 2], [3, 4]];\n$b = $a[5];\necho is_null($b) ? \"null\" : \"notnull\", \"\\n\";\n",
            "null\n",
            "Warning: Undefined array key 5\n",
        ),
        // Reading THROUGH the miss is PHP's other diagnostic, and execution continues.
        (
            "through.php",
            "<?php\n$a = [[1, 2], [3, 4]];\n$b = $a[5];\necho $b[1], \"\\n\";\necho \"after\\n\";\n",
            "\nafter\n",
            "Warning: Undefined array key 5\nWarning: Trying to access array offset on null\n",
        ),
        // An OBJECT element is the same 8-byte pointer slot and the same 0 sentinel.
        (
            "object.php",
            "<?php\nclass P { public int $v = 7; }\n$a = [new P()];\n$hit = $a[0];\necho $hit->v, \"\\n\";\n$miss = $a[9];\necho is_null($miss) ? \"null\" : \"notnull\", \"\\n\";\n",
            "7\nnull\n",
            "Warning: Undefined array key 9\n",
        ),
        // THREE levels chained — the case that read freed memory before the read took a
        // reference of its own.
        (
            "deep.php",
            "<?php\n$g = [[[1, 2], [3, 4]], [[5, 6], [7, 8]]];\necho $g[1][0][1], \"\\n\";\n",
            "6\n",
            "",
        ),
        // Three levels with VARIABLE indices, so nothing is decidable at compile time, mixed
        // with reads bound to locals and a `count()` of an inner array.
        (
            "vars.php",
            "<?php\n$g = [[[1, 2], [3, 4]], [[5, 6], [7, 8]]];\n$i = 1;\n$j = 0;\n$k = 1;\necho $g[$i][$j][$k], \"\\n\";\n$row = $g[0];\n$cell = $row[1];\necho $cell[0], \"\\n\";\necho count($g[1]), \"\\n\";\n",
            "6\n3\n2\n",
            "",
        ),
        // Enough elements that the outer array must GROW past its initial capacity while it is
        // already shaped to pointer slots.
        (
            "grows.php",
            "<?php\n$a = [[1], [2], [3], [4]];\necho count($a), \"\\n\";\necho $a[0][0], $a[1][0], $a[2][0], $a[3][0], \"\\n\";\n",
            "4\n1234\n",
            "",
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, source).unwrap();
        let built = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg(&path)
            .output()
            .expect("failed to compile the nested array read");
        assert!(
            built.status.success(),
            "{name} must compile: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join(name.replace(".php", ".wasm")))
            .current_dir(&dir)
            .output()
            .expect("failed to run the nested array read under Node");
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            expected_out,
            "{name}: php-src's own stdout"
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stderr),
            expected_err,
            "{name}: php-src's own diagnostics"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `number_format` answers php-src's bytes, under Node.
///
/// The pipeline is the one php-src's own answers measure out to — validated 315/315
/// on a model battery and 570/570 on a randomized differential fuzz before being
/// written here: round the value the way `round()` does (`__rt_round_places`, half-up
/// on the shortest decimal, so `number_format(2.675, 2)` is "2.68" where
/// `sprintf("%.2f", 2.675)` is "2.67"), render with EXACTLY max(0, decimals) fraction
/// digits through `__rt_fmt_float` (the same exact-digits renderer `sprintf`'s `%f`
/// uses), then group the integer part by thousands with the caller's separators.
///
/// What this pins, all measured on php-src 8.5.10:
///
/// - the rounding traps: `1.005` -> "1.01", `2.675` -> "2.68", `999.995` -> "1,000.00",
///   `0.1 + 0.2` -> "0.30", and the halfway cases round AWAY from zero (`2.5` -> "3",
///   `-2.5` -> "-3"), where `sprintf`'s `%f` rounds the exact binary value ties-to-even;
/// - negative decimals round to the tens and beyond (`1234.5678, -2` -> "1,200") and
///   render with no fraction at all;
/// - the separators are the caller's, multi-byte included (`".."`/`"--"`), and an
///   explicitly EMPTY separator removes the point or the grouping (`1234.5, 2, "", ""`
///   -> "123450"); the defaults are "," and ".";
/// - non-finite values are spelled lowercase and -INF loses its sign ("inf", "nan"),
///   where the (string) cast answers "INF"/"NAN"; a true zero drops its sign too
///   (`-0.0, 2` -> "0.00");
/// - large doubles render their EXACT digits with no scientific notation (`1e308`
///   answers its 309 digits grouped, `1e20` its 21), because the renderer works from
///   the double's exact decimal expansion;
/// - a literal decimals past php_intpow10's exact table (22) is refused at compile
///   time by name, the same way `round`'s precision is — the scale factor past 22 no
///   longer matches the `pow(10.0, n)` php-src calls to the last bit.
#[test]
fn test_cli_wasm_number_format_matches_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_number_format");

    // php-src 8.5.10's own bytes for this program, measured before being written here.
    let (stdout, stderr, code) = wasm_inventory_run(
        &dir,
        "nf.php",
        r#"<?php
echo number_format(1234567), "\n";
echo number_format(1234567, 2), "\n";
echo number_format(1234.56, 2), "\n";
echo number_format(1234.5678, 2), "\n";
echo number_format(1234.5678, 0), "\n";
echo number_format(0.5, 0), "\n";
echo number_format(1.5, 0), "\n";
echo number_format(2.5, 0), "\n";
echo number_format(-0.5, 0), "\n";
echo number_format(-1.5, 0), "\n";
echo number_format(-2.5, 0), "\n";
echo number_format(1234.5678, -1), "\n";
echo number_format(1234.5678, -2), "\n";
echo number_format(15, -1), "\n";
echo number_format(25, -1), "\n";
echo number_format(35, -1), "\n";
echo number_format(0.1 + 0.2, 1), "\n";
echo number_format(0.1 + 0.2, 2), "\n";
echo number_format(1.005, 2), "\n";
echo number_format(2.675, 2), "\n";
echo number_format(1e15, 2), "\n";
echo number_format(1e16, 2), "\n";
echo number_format(123456789012345, 2), "\n";
echo number_format(1e20, 2), "\n";
echo number_format(0.000123, 6), "\n";
echo number_format(1.0, 5), "\n";
echo number_format(-1234.5, 2), "\n";
echo number_format(1234.5678, 2, ",", "."), "\n";
echo number_format(1234.5678, 2, "..", "--"), "\n";
echo number_format(INF), "\n";
echo number_format(NAN), "\n";
echo number_format(-INF), "\n";
echo number_format(1e308, 2), "\n";
echo number_format(999.995, 2), "\n";
echo number_format(0.495, 2), "\n";
echo number_format(0.5, 2), "\n";
echo number_format(-0.0, 2), "\n";
echo number_format(-0.0), "\n";
echo number_format(1234.5, 2, "", ""), "\n";
echo number_format(1234.5, 2, "", " "), "\n";
echo number_format(5e-324, 2), "\n";
echo number_format(0.285, 2), "\n";
echo number_format(0.275, 2), "\n";
echo number_format(999999.995, 2), "\n";
echo number_format(123, 0), "\n";
echo number_format(1234, 0), "\n";
echo number_format(12345, 0), "\n";
echo number_format(123456, 0), "\n";
echo number_format(1234567, 0), "\n";
echo number_format(-1234567.891, 3), "\n";
echo number_format(0, 2), "\n";
echo number_format(100, 2), "\n";
echo number_format(1000, 2), "\n";
echo number_format(10000, 2), "\n";
"#,
        &[],
        &[],
    );
    assert_eq!(code, Some(0), "the number_format probe trapped: {stderr}");
    assert_eq!(
        stdout,
        concat!(
            "1,234,567\n",
            "1,234,567.00\n",
            "1,234.56\n",
            "1,234.57\n",
            "1,235\n",
            "1\n",
            "2\n",
            "3\n",
            "-1\n",
            "-2\n",
            "-3\n",
            "1,230\n",
            "1,200\n",
            "20\n",
            "30\n",
            "40\n",
            "0.3\n",
            "0.30\n",
            "1.01\n",
            "2.68\n",
            "1,000,000,000,000,000.00\n",
            "10,000,000,000,000,000.00\n",
            "123,456,789,012,345.00\n",
            "100,000,000,000,000,000,000.00\n",
            "0.000123\n",
            "1.00000\n",
            "-1,234.50\n",
            "1.234,57\n",
            "1--234..57\n",
            "inf\n",
            "nan\n",
            "inf\n",
            "100,000,000,000,000,001,097,906,362,944,045,541,740,492,309,677,311,846,336,810,682,903,157,585,404,911,491,537,163,328,978,494,688,899,061,249,669,721,172,515,611,590,283,743,140,088,328,307,009,198,146,046,031,271,664,502,933,027,185,697,489,699,588,559,043,338,384,466,165,001,178,426,897,626,212,945,177,628,091,195,786,707,458,122,783,970,171,784,415,105,291,802,893,207,873,272,974,885,715,430,223,118,336.00\n",
            "1,000.00\n",
            "0.50\n",
            "0.50\n",
            "0.00\n",
            "0\n",
            "123450\n",
            "1 23450\n",
            "0.00\n",
            "0.29\n",
            "0.28\n",
            "1,000,000.00\n",
            "123\n",
            "1,234\n",
            "12,345\n",
            "123,456\n",
            "1,234,567\n",
            "-1,234,567.891\n",
            "0.00\n",
            "100.00\n",
            "1,000.00\n",
            "10,000.00\n",
        )
    );
    assert_eq!(stderr, "", "no diagnostic belongs here");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `php://memory` and `php://temp`, which are streams with no host file behind them.
///
/// Every other stream this target opens is a WASI fd, and WASI is capability-based: without a
/// preopened directory there is no filesystem at all. An in-memory stream needs none of that, so
/// it is opened before the preopen probe and works under a host that granted nothing. The
/// descriptor's ADDRESS is the handle, with a high bit set so the two spaces cannot collide, and
/// the bytes live in a separate block — which is what lets a write grow the stream without
/// invalidating the handle the script is holding.
///
/// Two behaviours were measured rather than assumed, and both would have been wrong by
/// intuition. `feof` is set by a read that ASKED for more than was there, not by one that merely
/// finished at the end: requesting 5 of 5 leaves it FALSE, requesting 100 of 6 sets it TRUE even
/// though 6 bytes came back. And a mid-stream write OVERWRITES rather than inserting, so
/// `"abcdef"` rewound and written `"XY"` reads back `"XYcdef"` at length 6.
#[test]
fn test_cli_wasm_reads_and_writes_an_in_memory_stream() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_memory_stream");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function yn(bool $b): string { return $b ? "T" : "F"; }
$h = fopen("php://memory", "r+");
echo yn($h !== false), "|";
echo fwrite($h, "hello "), "|", fwrite($h, "world"), "|", ftell($h), "\n";
rewind($h);
echo ftell($h), "|", fread($h, 5), "|", yn(feof($h)), "|";
echo fread($h, 100), "|", yn(feof($h)), "|", yn(fclose($h)), "\n";
$e = fopen("php://memory", "r+");
fwrite($e, "abcde");
rewind($e);
echo fread($e, 5), "|", yn(feof($e)), "|[", fread($e, 1), "]|", yn(feof($e)), "\n";
fclose($e);
$g = fopen("php://memory", "r+");
fwrite($g, "abcdef");
rewind($g);
fwrite($g, "XY");
rewind($g);
echo fread($g, 10), "|", ftell($g), "\n";
fclose($g);
$t = fopen("php://temp", "w+");
fwrite($t, "abc");
rewind($t);
echo fread($t, 10), "|", yn(fclose($t)), "\n";
$z = fopen("php://memory", "r+");
echo "[", fread($z, 4), "]|", yn(feof($z)), "\n";
fclose($z);
$b = fopen("php://memory", "r+");
for ($i = 0; $i < 200; $i++) { fwrite($b, "xy"); }
rewind($b);
echo strlen(fread($b, 1000)), "\n";
fclose($b);
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the memory-stream probe to WASM");
    assert!(
        output.status.success(),
        "memory-stream compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // No `preopens`: an in-memory stream must work with no filesystem authority at all.
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the memory-stream probe under Node");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "T|6|5|11\n\
         0|hello|F| world|T|T\n\
         abcde|F|[]|T\n\
         XYcdef|6\n\
         abc|T\n\
         []|T\n\
         400\n",
        "php-src 8.5.6's own answers ({})",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies a relational comparison against a BOXED value, which is not a cast then a compare.
///
/// `$n <= 1` with `$n` untyped lowers to `cast Mixed -> I64` then `icmp`, and that pair is not
/// what PHP does. Measured on php-src 8.5.6 and validated on 1200 random pairs across the i64
/// boundary: a non-numeric string makes PHP render the LONG as a string and compare BYTES, so
/// `"abc" <= 1` is false where the cast answers 0 and reports true; a bool or null turns BOTH
/// sides into booleans; an array outranks any scalar; and a NaN answers 1 either way.
///
/// The native backend still takes the cast and gets `"abc"` and `0.5` wrong on both operators.
#[test]
fn test_cli_wasm_relational_comparison_of_a_boxed_value_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_boxed_comparison");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function le1($n) { return $n <= 1 ? "yes" : "no"; }
function gt0($n) { return $n > 0 ? "Y" : "N"; }
foreach ([0, 1, 2, "abc", "0", "2", 0.5, true, false, null, "", "7abc", " 7 "] as $v) {
  echo le1($v), gt0($v), "|";
}
echo "\n";
function fib($n) {
    if ($n <= 1) { return $n; }
    return fib($n - 1) + fib($n - 2);
}
echo fib(10), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the boxed comparisons to WASM");
    assert!(
        output.status.success(),
        "boxed comparison compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the boxed comparisons under Node");
    assert!(
        run.status.success(),
        "boxed comparisons must not terminate: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    // php-src's own answers. `"abc"` and `0.5` are the two the cast gets wrong.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "yesN|yesY|noY|noY|yesN|noY|yesY|yesY|yesN|yesN|yesN|noY|noY|\n",
            "55\n",
        ),
        "the recursive fib exercises returning an untyped PARAMETER, which hands the caller a \
         BORROW it would otherwise free while still holding it"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `round` and `sprintf`'s radix conversions against php-src.
///
/// PHP's `round` is half away from ZERO, where WebAssembly's `f64.nearest` is half to EVEN — it
/// answers 2 for `round(2.5)` where PHP answers 3. The naive repair `floor(|x| + 0.5)` is worse:
/// the addition is inexact, so `round(0.49999999999999994)` answers 1 instead of 0, and above
/// 2^52 it perturbs values that are already integers. Comparing against `trunc(x)` is exact, and
/// `f64.trunc` carries the sign of zero, which PHP prints — `round(-0.4)` is `-0`.
///
/// `%x`, `%X`, `%b` and `%o` read the argument as UNSIGNED, so `-1` prints as `ffffffffffffffff`
/// and no sign is ever emitted whatever the flags say.
#[test]
fn test_cli_wasm_round_and_radix_conversions_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_round");
    let php_path = dir.join("main.php");
    fs::write(&php_path, ROUND_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the round probe");
    assert!(
        output.status.success(),
        "round compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the round probe under Node");
    assert!(
        run.status.success(),
        "round probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), ROUND_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Integer and float unary/binary operators over runtime-typed values (`$argc` keeps the
/// optimizer from folding them away) match php-src.
///
/// Reaches `ichecked_sub` (main lowers `-$k` to a checked `0 - $k`, not `ineg`), `ibit_or`,
/// `ibit_xor`, `ibit_not`, `fadd`, `fsub`, `fdiv`, `fneg`, `fcmp`, `i_to_f`, `cast`, and the
/// `concat_reset`/`nop` every statement leaves behind.
#[test]
fn test_cli_wasm_scalar_operators_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_scalar_ops");
    wasm_inventory_expect_php_output(
        &dir,
        "scalar_ops.php",
        r#"<?php
$k = $argc;
$a = -$k; $b = ($k + 2) | 4; $c = ($k + 4) ^ 1; $d = ~$k;
$x = $k + 1.5; $y = $x - 0.5; $z = $y / 2.0; $n = -$z;
echo $a, ",", $b, ",", $c, ",", $d, ",", $x, ",", $y, ",", $z, ",", $n, "\n";
if ($x < 3.0) { echo "lt\n"; }
"#,
        &[
            Op::ICheckedSub,
            Op::IBitOr,
            Op::IBitXor,
            Op::IBitNot,
            Op::FAdd,
            Op::FSub,
            Op::FDiv,
            Op::FNeg,
            Op::FCmp,
            Op::IToF,
            Op::Cast,
            Op::ConcatReset,
            Op::Nop,
        ],
        &["F64", "I64", "Void"],
        "-1,7,4,-2,2.5,2,1,-1\nlt\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `sort` and `rsort` over scalar arrays, on 64 orderings against php-src.
///
/// The sort is STABLE — PHP's have been since 8.0 — so the swap test is strict and equal
/// elements keep their order. It copy-on-write-uniques first and answers the array pointer, which
/// the call site writes back: `sort($a)` rebinds `$a`.
///
/// String and Mixed elements stay refused. PHP orders strings with its standard comparison, where
/// two numeric strings compare NUMERICALLY — `sort(["10", "9"])` answers `9, 10` — and that rule
/// is not this helper's.
#[test]
fn test_cli_wasm_scalar_sorts_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_sort");
    let php_path = dir.join("main.php");
    fs::write(&php_path, SORT_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the sort probe");
    assert!(
        output.status.success(),
        "sort compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the sort probe under Node");
    assert!(
        run.status.success(),
        "sort probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), SORT_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the audited `settype($float, "integer")` subset on wasm32-wasi.
///
/// The variable is a float-then-int local (a BOXED slot), the conversion is the `(int)`
/// cast's own truncation toward zero, and the answer is `true`. The expected bytes are
/// `php -n`'s own output for this fixture, measured on php-src 8.5.6. One call uses the
/// result, one ignores it — the void form used to be the easy way to leave a stray
/// constant on the operand stack.
#[test]
fn test_cli_wasm_settype_float_to_integer_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_settype_float_int");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
$y = 3.14;
$ok = settype($y, "integer");
echo $y, " ", gettype($y), " ", $ok ? "T" : "F", "\n";
$n = -7.9;
settype($n, "integer");
echo $n, "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile settype to WASM");
    assert!(
        output.status.success(),
        "settype float-to-integer failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if Command::new("wasmer").arg("--version").output().is_ok() {
        let run = Command::new("wasmer")
            .arg("run")
            .arg(dir.join("main.wasm"))
            .current_dir(&dir)
            .output()
            .expect("failed to run settype under Wasmer");
        assert!(
            run.status.success(),
            "settype narrowing trapped: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "3 integer T\n-7\n",
            "php -n's own answers"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `sha1` reproduces php-src, block boundaries included.
///
/// Every SHA-1 word is BIG-endian, which is where an implementation usually diverges, and the
/// padding rule is the other: one `0x80` byte, zeros up to 56 bytes past a 64-byte boundary, then
/// the BIT length as a big-endian 64-bit word. The sample lengths sit either side of every
/// boundary that rule turns on — 55/56/57, 63/64/65, 119/120, 127/128 — because a digest that is
/// right for short inputs and wrong for those is the usual failure.
#[test]
fn test_cli_wasm_sha1_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_sha1");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function h(string $s): void { echo sha1($s), "\n"; }
h("");
h("a");
h("abc");
h("message digest");
h("The quick brown fox jumps over the lazy dog");
h("\x00\x01\xff");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
h("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile sha1 to WASM");
    assert!(
        output.status.success(),
        "sha1 compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run sha1 under Node");
    assert!(
        run.status.success(),
        "sha1 trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own digests, which are the published SHA-1 test vectors.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "da39a3ee5e6b4b0d3255bfef95601890afd80709\n",
            "86f7e437faa5a7fce15d1ddcb9eaeaea377667b8\n",
            "a9993e364706816aba3e25717850c26c9cd0d89d\n",
            "c12252ceda8be8994d5fa0290a47231c1d16aae3\n",
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12\n",
            "c63e8274458bc7501e7c981f6394ced6d4490fda\n",
            "b05d71c64979cb95fa74a33cdb31a40d258ae02e\n",
            "c1c8bbdc22796e28c0e15163d20899b65621d65a\n",
            "c2db330f6083854c99d4b5bfb6e8f29f201be699\n",
            "f08f24908d682555111be7ff6f004e78283d989a\n",
            "03f09f5b158a7a8cdad920bddc29b81c18a551f5\n",
            "0098ba824b5c16427bd7a1122a5a442a25ec644d\n",
            "11655326c708d70319be2610e8a57d9a5b959d3b\n",
            "ee971065aaa017e0632a8ca6c77bb3bf8b1dfc56\n",
            "f34c1488385346a55709ba056ddd08280dd4c6d6\n",
            "89d95fa32ed44a7c610b7ee38517ddf57e0bb975\n",
            "ad5b3fdbcb526778c2839d2f151ea753995e26a0\n",
            "e61cfffe0d9195a525fc6cf06ca2d77119c24a40\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// php's `<=>`, across each storage the three ordering helpers serve.
///
/// The interesting inputs are the ones where a plausible shortcut gives a different answer:
///
/// * `PHP_INT_MAX <=> PHP_INT_MAX - 1` is 1, and 0 if the longs were converted to doubles;
/// * a NaN answers 1 in BOTH directions, where a plain `gt - lt` answers 0;
/// * a boxed operand is not "cast then compare" — `$m[3] <=> null` with `$m[3]` true makes
///   both sides booleans, which is php's rule and not a numeric one;
/// * `2 <=> $m[0]` puts the plain long on the LEFT, which the cell-first helper serves
///   mirrored.
///
/// The two usort comparators at the end are the shape `<=>` exists for.
#[test]
fn test_cli_wasm_spaceship_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_spaceship");
    let php_path = dir.join("main.php");
    fs::write(&php_path, SPACESHIP_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the spaceship probe");
    assert!(
        output.status.success(),
        "spaceship compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the spaceship probe under Node");
    assert!(
        run.status.success(),
        "spaceship probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), SPACESHIP_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `sprintf`'s `%f` rounds the EXACT binary value with ties-to-even.
///
/// This is C's rule and NOT `number_format`'s, which is the distinction worth pinning:
/// `sprintf("%.2f", 2.675)` is 2.67 because the double is really 2.67499…, while
/// `number_format(2.675, 2)` is 2.68 because it rounds the shortest decimal that round-trips.
/// Ties go to even, so `%.0f` gives 0 for 0.5, 2 for 1.5 AND 2 for 2.5.
///
/// Non-finite values IGNORE the field entirely — `%08.2f` of INF is `INF`, not `00000INF` — and
/// PHP spells NaN with that capitalisation. A true zero drops its sign, so `-0.0` prints `0.00`,
/// while a negative value that merely rounds to zero keeps it.
#[test]
fn test_cli_wasm_sprintf_float_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_sprintf_float");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function f(float $v): void {
    echo "[", sprintf("%f", $v), "][", sprintf("%.0f", $v), "][", sprintf("%.2f", $v), "][", sprintf("%10.2f", $v), "][", sprintf("%-10.2f", $v), "][", sprintf("%010.2f", $v), "][", sprintf("%+.2f", $v), "]\n";
}
f(0.0); f(1.5); f(-1.5); f(2.5); f(0.125); f(-0.125); f(2.675); f(1234.5678); f(9.99); f(-0.4);
echo sprintf("%08.2f", INF), "|", sprintf("%-8.2f", -INF), "|", sprintf("%+.2f", NAN), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile sprintf %f to WASM");
    assert!(
        output.status.success(),
        "sprintf %f compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run sprintf %f under Node");
    assert!(
        run.status.success(),
        "sprintf %f trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "[0.000000][0][0.00][      0.00][0.00      ][0000000.00][+0.00]\n",
            "[1.500000][2][1.50][      1.50][1.50      ][0000001.50][+1.50]\n",
            "[-1.500000][-2][-1.50][     -1.50][-1.50     ][-000001.50][-1.50]\n",
            "[2.500000][2][2.50][      2.50][2.50      ][0000002.50][+2.50]\n",
            "[0.125000][0][0.12][      0.12][0.12      ][0000000.12][+0.12]\n",
            "[-0.125000][-0][-0.12][     -0.12][-0.12     ][-000000.12][-0.12]\n",
            "[2.675000][3][2.67][      2.67][2.67      ][0000002.67][+2.67]\n",
            "[1234.567800][1235][1234.57][   1234.57][1234.57   ][0001234.57][+1234.57]\n",
            "[9.990000][10][9.99][      9.99][9.99      ][0000009.99][+9.99]\n",
            "[-0.400000][-0][-0.40][     -0.40][-0.40     ][-000000.40][-0.40]\n",
            "INF|-INF|NaN\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `sprintf` reproduces php-src's formatting, which is NOT C's.
///
/// The format is required to be a LITERAL, so it is parsed once at compile time and the module
/// carries a fixed sequence of appends rather than a format interpreter — which is what an AOT
/// compiler should do with a format it already knows. A computed format is refused by the audit.
///
/// Three rules here are php-src's and not C's, each measured before the parser was written:
/// the LAST padding flag wins, so `%'x03d` pads with zeros while `%0'x3d` pads with `x`; `-`
/// cancels a ZERO pad on `%d` but NOT on `%s`, so `%-08d` is space-padded while `%-03s` is
/// zero-padded; and zeros go AFTER the sign while spaces go before it, making `%05d` of -7
/// come out `-0007`.
#[test]
fn test_cli_wasm_sprintf_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_sprintf");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function d(int $n): void { echo "[", sprintf("%d", $n), "][", sprintf("%5d", $n), "][", sprintf("%-5d", $n), "][", sprintf("%05d", $n), "][", sprintf("%+d", $n), "]\n"; }
function s(string $v): void { echo "[", sprintf("%s", $v), "][", sprintf("%5s", $v), "][", sprintf("%-5s", $v), "][", sprintf("%.2s", $v), "][", sprintf("%05s", $v), "]\n"; }
d(0); d(7); d(-7); d(12345);
s(""); s("ab"); s("abcdef");
echo sprintf("a%%b"), "|", sprintf("%s-%d", "x", 5), "|", sprintf("%2\$s %1\$s", "world", "hello"), "|", sprintf("%1\$s%1\$s", "ab"), "\n";
echo sprintf("literal"), "|", sprintf("%d%%", 50), "|", sprintf("[%5s|%-5d]", "ab", 7), "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile sprintf to WASM");
    assert!(
        output.status.success(),
        "sprintf compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run sprintf under Node");
    assert!(
        run.status.success(),
        "sprintf trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "[0][    0][0    ][00000][+0]\n",
            "[7][    7][7    ][00007][+7]\n",
            "[-7][   -7][-7   ][-0007][-7]\n",
            "[12345][12345][12345][12345][+12345]\n",
            "[][     ][     ][][00000]\n",
            "[ab][   ab][ab   ][ab][000ab]\n",
            "[abcdef][abcdef][abcdef][ab][abcdef]\n",
            "a%b|x-5|hello world|abab\n",
            "literal|50%|[   ab|7    ]\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A function's `static $x` across every storage width this target can hold.
///
/// The three opcodes — `Op::InitStaticLocal`, `Op::LoadStaticLocal`, `Op::StoreStaticLocal` --
/// are one cell of 16 bytes plus an initializer flag, keyed by `(function, variable)`. Every
/// line of the probe is a separate way that arrangement can be got wrong, and each one was
/// measured against php-src rather than reasoned about:
///
/// * `counter()` reads the cell as an INT although the cell is typed Mixed, because checked
///   arithmetic widens — the load has to unbox, and returning the raw cell pointer failed
///   module validation with "expected i64, found i32";
/// * `a()`/`b()` prove the key is the pair and not the name;
/// * `toggle()` proves the flag is separate storage: `false` and "never written" are the same
///   bytes, so a value-based guard would re-run the initializer on every call;
/// * `collect()` grows an array, and `__rt_array_grow` FREES the old block, so the cell has to
///   take the new pointer — without that write-back `print_r` answered four copies of a raw
///   pointer where php prints three integers;
/// * `depth()` re-enters the function before the first call returns;
/// * `Reg::a`/`Reg::b` are two methods of one class, and `$box`/`$other` two instances sharing
///   one cell, which is what php does.
#[test]
fn test_cli_wasm_static_locals_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_static_locals");
    let php_path = dir.join("main.php");
    fs::write(&php_path, STATIC_LOCAL_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the static-local probe");
    assert!(
        output.status.success(),
        "static-local compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the static-local probe under Node");
    assert!(
        run.status.success(),
        "static-local probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), STATIC_LOCAL_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Static properties: defaults of every slottable type, reads, writes, a string reassigned and
/// concatenated, the shared storage an inherited static has — and the three forms that used to be
/// refused: `self::`, `static::`, and an ARRAY-typed slot whose default has to be built rather
/// than stamped, since static data can carry bytes but not a heap block.
#[test]
fn test_cli_wasm_static_properties_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_statics");
    let php_path = dir.join("main.php");
    fs::write(&php_path, STATIC_PROPERTY_SOURCE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the static-property probe");
    assert!(
        output.status.success(),
        "static-property compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the static-property probe under Node");
    assert!(
        run.status.success(),
        "static-property probe trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    assert_eq!(String::from_utf8_lossy(&run.stdout), STATIC_PROPERTY_EXPECTED);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `str_pad` reproduces php-src, including where it does NOT raise.
///
/// The empty-pad `ValueError` fires only when padding is actually needed: `str_pad("abc", 2, "")`
/// answers `"abc"` rather than raising, so the guard tests the target length as well as the pad.
/// A target at or below the current length — including a negative one — returns the subject
/// untouched. The default pad is a single space, synthesized rather than interned, so a module
/// that never calls the two-argument form carries no segment for it.
#[test]
fn test_cli_wasm_str_pad_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_str_pad");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function p2(string $s, int $n): void { echo "[", str_pad($s, $n), "]|"; }
function p3(string $s, int $n, string $p): void { echo "[", str_pad($s, $n, $p), "]|"; }
p2("ab", 5); p2("ab", 1); p2("ab", 2); p2("ab", 0); p2("ab", -3); p2("", 4); echo "\n";
p3("ab", 7, "xy"); p3("ab", 8, "xyz"); p3("a", 6, "12"); p3("abc", 4, "xy"); p3("abc", 3, ""); p3("abc", 2, ""); echo "\n";
p3("", 3, "ab"); p3("abc", 5, " "); p3("h\xc3\xa9", 6, "\x00\x01"); echo "\n";
function guard(string $s, int $n, string $p): void {
    try { echo "[", str_pad($s, $n, $p), "]"; } catch (\ValueError $e) { echo "V:", $e->getMessage(); }
    echo "|";
}
guard("abc", 5, ""); guard("abc", 2, ""); echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile str_pad to WASM");
    assert!(
        output.status.success(),
        "str_pad compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run str_pad under Node");
    if !run.status.success() && String::from_utf8_lossy(&run.stderr).contains("CompileError") {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    assert!(
        run.status.success(),
        "the caught ValueError still killed the program: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"[ab   ]|[ab]|[ab]|[ab]|[ab]|[    ]|\n".as_slice(),
        b"[abxyxyx]|[abxyzxyz]|[a12121]|[abcx]|[abc]|[abc]|\n".as_slice(),
        b"[aba]|[abc  ]|[h\xc3\xa9\x00\x01\x00]|\n".as_slice(),
        b"[V:str_pad(): Argument #3 ($pad_string) must not be empty|[abc]|\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `str_repeat` answers like php-src and RAISES php-src's ValueError.
///
/// PHP does not clamp a negative `$times` to zero, it raises a `ValueError` an ordinary `catch`
/// receives — so this is the first builtin on this target whose failure is a PHP exception rather
/// than a machine guard, and it reuses the raise path the arithmetic errors already take. A count
/// of zero is NOT a failure: it answers the empty string.
#[test]
fn test_cli_wasm_str_repeat_matches_php_and_raises_its_value_error() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_str_repeat");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function r(string $s, int $n): string { return str_repeat($s, $n); }
echo bin2hex(r("ab", 0)), "|", bin2hex(r("ab", 1)), "|", bin2hex(r("ab", 3)), "|", bin2hex(r("", 5)), "|", bin2hex(r("a", 7)), "\n";
try { echo bin2hex(r("a", -1)), "\n"; } catch (\ValueError $e) { echo "caught|", get_class($e), "|", $e->getMessage(), "\n"; }
echo "end\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile str_repeat to WASM");
    assert!(
        output.status.success(),
        "str_repeat compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run str_repeat under Node");
    if !run.status.success() && String::from_utf8_lossy(&run.stderr).contains("CompileError") {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    assert!(
        run.status.success(),
        "the caught ValueError still killed the program: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "|6162|616261626162||61616161616161\n",
            "caught|ValueError|str_repeat(): Argument #2 ($times) must be greater than or equal to 0\n",
            "end\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `str_replace` and `crc32` reproduce php-src.
///
/// `str_replace` scans left to right, NON-overlapping, and never rescans what it wrote — which is
/// what makes `str_replace("a", "ab", "a")` answer `"ab"` instead of looping, and
/// `str_replace("ab", "ba", "abab")` answer `"baba"`. An EMPTY search matches nothing and returns
/// the subject, php-src's own guard against that loop. `crc32` is checked against the standard
/// IEEE 802.3 vectors, including the quick-brown-fox one, and answers PHP's UNSIGNED 32-bit
/// value rather than a sign-extended one.
#[test]
fn test_cli_wasm_str_replace_and_crc32_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_str_replace_crc32");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function r(string $se, string $rp, string $su): void { echo "[", str_replace($se, $rp, $su), "]|"; }
r("a","b","aaa"); r("aa","b","aaaa"); r("aa","b","aaa"); r("","x","abc"); r("a","","aaa"); r("abc","x","abcabc"); echo "\n";
r("a","aa","aaa"); r("x","y","abc"); r("a","b",""); r("ab","ba","abab"); r("a","ab","a"); r("\x00","X","a\x00b"); echo "\n";
r("\xc3\xa9","E","h\xc3\xa9llo"); r("ll","LL","hello"); r("o","0","foo bar boo"); echo "\n";
function c(string $s): void { echo crc32($s), "|"; }
c(""); c("a"); c("abc"); c("hello world"); c("\x00\x01\xff"); c("The quick brown fox jumps over the lazy dog"); echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile str_replace/crc32 to WASM");
    assert!(
        output.status.success(),
        "str_replace/crc32 compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run str_replace/crc32 under Node");
    assert!(
        run.status.success(),
        "str_replace/crc32 trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"[bbb]|[bb]|[ba]|[abc]|[]|[xx]|\n".as_slice(),
        b"[aaaaaa]|[abc]|[]|[baba]|[ab]|[aXb]|\n".as_slice(),
        b"[hEllo]|[heLLo]|[f00 bar b00]|\n".as_slice(),
        b"0|3904355907|891568578|222957957|3411544030|1095738169|\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `str_split` cuts into chunks the way php-src does, empty subject included.
///
/// The final chunk is SHORT when the length does not divide evenly, and an EMPTY subject yields
/// the EMPTY array — PHP 8.2's behaviour, and the opposite of `explode`, whose tail is always
/// pushed so `explode(",", "")` is `[""]`. A chunk length below one raises php-src's ValueError
/// rather than being clamped.
///
/// Each helper calls `str_split` TWICE per invocation, once for the count and once for the
/// contents, so a lowering whose scratch locals collide on a second call fails to assemble here.
#[test]
fn test_cli_wasm_str_split_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_str_split");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function s2(string $x, int $n): void { echo count(str_split($x, $n)), ":", implode("|", str_split($x, $n)), " "; }
function s1(string $x): void { echo count(str_split($x)), ":", implode("|", str_split($x)), " "; }
s2("abcdef",1); s2("abcdef",2); s2("abcdef",3); s2("abcdef",4); s2("abcdef",6); s2("abcdef",99); echo "\n";
s2("",1); s2("",5); s2("a",1); s2("ab",1); s2("abc",2); s2("h\xc3\xa9llo",2); echo "\n";
s1("abc"); s1(""); s1("\x00\x01"); echo "\n";
function guard(string $x, int $n): void {
    try { echo implode("|", str_split($x, $n)); } catch (\ValueError $e) { echo "V:", $e->getMessage(); }
    echo " ";
}
guard("abc", 0); guard("abc", -1); echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile str_split to WASM");
    assert!(
        output.status.success(),
        "str_split compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run str_split under Node");
    if !run.status.success() && String::from_utf8_lossy(&run.stderr).contains("CompileError") {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    assert!(
        run.status.success(),
        "the caught ValueError still killed the program: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"6:a|b|c|d|e|f 3:ab|cd|ef 2:abc|def 2:abcd|ef 1:abcdef 1:abcdef \n".as_slice(),
        b"0: 0: 1:a 2:a|b 2:ab|c 3:h\xc3|\xa9l|lo \n".as_slice(),
        b"3:a|b|c 0: 2:\x00|\x01 \n".as_slice(),
        b"V:str_split(): Argument #2 ($length) must be greater than 0 V:str_split(): Argument #2 ($length) must be greater than 0 \n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// `fgetc`, `readfile`, `flock` and `tmpfile` match php, and the temp file does not survive.
///
/// The directory listing is part of the assertion, not a tidiness check: WASI preview1 cannot
/// unlink an open file, so `tmpfile()` leaves a real entry behind until `fclose` removes it. A
/// leak there would be invisible in stdout and would collide with the next `tmpfile()`.
#[test]
fn test_cli_wasm_stream_extensions_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_stream_ext");
    let php_path = dir.join("main.php");
    fs::write(&php_path, STREAM_EXT_PHP).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the stream extensions to WASM");
    assert!(
        output.status.success(),
        "stream-extension compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true, preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the stream extensions under Node");
    assert!(
        run.status.success(),
        "stream extensions trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same file.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "fgetc: hi!\nreadfile: hi! (3 bytes)\nlocked file: exclusive write\ntmpfile contents: ephemeral\ndone\n",
    );

    // The temp file must be gone: `fclose` is the only chance to unlink it.
    let leftovers: Vec<String> = fs::read_dir(&dir)
        .expect("failed to list the work directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".elephc_tmp"))
        .collect();
    assert!(leftovers.is_empty(), "tmpfile left {leftovers:?} behind");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the three stream tuners answer what php-src answers, under Node.
///
/// None of them changes how this target reads or writes — reads and writes go straight to
/// `fd_read`/`fd_write` or to an in-memory buffer, with no layer to size — so what is under
/// test is purely what the CALL answers. Two of the three answers are not what they look like,
/// and both were measured on php-src 8.5.10 rather than assumed:
///
/// - `stream_set_write_buffer()` answers **-1**, not 0, on `php://memory`, `php://temp`, a file
///   opened for reading, a file opened for writing and `php://stdout` alike. -1 is php's "this
///   stream has no such option", which is exactly true here. The NATIVE backend answers 0, so
///   this target matches php on a line native does not — and `examples/stream-chunk-size`'s own
///   comment, which says both return 0, describes native rather than php.
/// - A non-positive chunk size is a `ValueError` and leaves the recorded size UNCHANGED: after
///   a refused call the next one still reports what was there before it, which is why the guard
///   runs before the helper rather than inside it.
///
/// The rest is state: the size defaults to 8192, is per STREAM, and a closed fd's entry is
/// cleared — WASI recycles fd numbers, and php hands a reopened file the default again.
#[test]
fn test_cli_wasm_stream_tuners_match_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_stream_tuners");
    let php_path = dir.join("main.php");
    let source = r#"<?php
$h = fopen("php://memory", "r+");
echo "first=", stream_set_chunk_size($h, 1), "\n";
echo "second=", stream_set_chunk_size($h, 8192), "\n";

// A refused size raises, and leaves the recorded one alone.
try { stream_set_chunk_size($h, 0); } catch (Throwable $e) { echo "zero=", get_class($e), "\n"; }
try { stream_set_chunk_size($h, -5); } catch (ValueError $e) { echo "neg=", $e->getMessage(), "\n"; }
echo "unchanged=", stream_set_chunk_size($h, 99), "\n";

// Two streams keep two sizes.
$a = fopen("php://memory", "r+");
$b = fopen("php://memory", "r+");
echo "a=", stream_set_chunk_size($a, 111), " b=", stream_set_chunk_size($b, 222), "\n";
echo "a2=", stream_set_chunk_size($a, 1), " b2=", stream_set_chunk_size($b, 1), "\n";

// A recycled fd starts over at the default.
$f = fopen("tune.txt", "w");
echo "file=", stream_set_chunk_size($f, 333), "\n";
fclose($f);
$g = fopen("tune.txt", "w");
echo "reopened=", stream_set_chunk_size($g, 444), "\n";
fclose($g);

echo "read=", stream_set_read_buffer($h, 0), " write=", stream_set_write_buffer($h, 0), "\n";
echo "read2=", stream_set_read_buffer($h, 4096), " write2=", stream_set_write_buffer($h, 4096), "\n";
"#;
    fs::write(&php_path, source).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the stream-tuner probe");
    assert!(
        output.status.success(),
        "stream-tuner probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true,
  preopens: { ".": "." } });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the stream-tuner probe under Node");
    let expected = concat!(
        "first=8192\n",      // php's default for a fresh stream
        "second=1\n",        // the previous size, not the new one
        "zero=ValueError\n",
        "neg=stream_set_chunk_size(): Argument #2 ($size) must be greater than 0\n",
        "unchanged=8192\n",  // the refused calls recorded nothing
        "a=8192 b=8192\n",
        "a2=111 b2=222\n",   // two streams, two sizes
        "file=8192\n",
        "reopened=8192\n",   // a recycled fd does not inherit 333
        "read=0 write=-1\n", // php's answers, and -1 is not a typo
        "read2=0 write2=-1\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    // php-src is the reference for every one of those lines, not this test's own expectation.
    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and the wasm module disagree about the stream tuners"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Compiles exact strict scalar/string/object equality through the public PHP
/// frontend for every supported compiler profile and verifies raw execution.
///
/// This is target execution coverage; the pinned php-src differential oracle is
/// a separate W1 gate and must not be inferred from this hand-authored matrix.
#[test]
fn test_cli_wasm_strict_equality_executes_supported_profiles() {
    if wasmer_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_strict_equality");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function integer_value(int $value): int {
    return $value;
}
function boolean_value(bool $value): bool {
    return $value;
}
function float_value(float $value): float {
    return $value;
}
function string_value(string $value): string {
    return $value;
}
class ChildValue {}

$one = integer_value(1);
$two = integer_value(2);
$true = boolean_value(true);
$false = boolean_value(false);
$nan = float_value(NAN);
$positiveZero = float_value(0.0);
$negativeZero = float_value(-0.0);
$empty = string_value("");
$binary = string_value("a\0b\xFF");
$sameBinary = string_value("a\0b\xFF");
$prefix = string_value("a\0b");
$differentBinary = string_value("a\0c\xFF");
$object = new ChildValue();
$otherObject = new ChildValue();
$null = null;

echo $one === integer_value(1); echo ",";
echo $one !== $two; echo ",";
echo $true === boolean_value(true); echo ",";
echo $true !== $false; echo ",";
echo $one !== string_value("1"); echo ",";
echo $nan !== $nan; echo ",";
echo $positiveZero === $negativeZero; echo ",";
echo $empty === string_value(""); echo ",";
echo $binary === $sameBinary; echo ",";
echo $binary !== $prefix; echo ",";
echo $binary !== $differentBinary; echo ",";
echo $object !== $null; echo ",";
echo $object !== $otherObject; echo ",";
echo $object === $object; echo ",";
echo $null === null; echo ",";
echo $false !== $null; echo ",";
echo $one === $two; echo ",";
echo $one !== integer_value(1); echo ",";
echo $nan === $nan; echo ",";
echo $positiveZero !== $negativeZero; echo ",";
echo $binary !== $sameBinary; echo ",";
echo $object !== $object; echo ",";
echo $one === string_value("1"); echo ",";
echo match ("need" . string_value("le")) {
    "needle" . string_value("") => true,
    default => false,
}; echo ",";
echo match ("need" . string_value("le")) {
    "other" . string_value("") => false,
    default => true,
}; echo ",";
echo match (new ChildValue()) {
    new ChildValue() => false,
    default => true,
}; echo ",";
"#,
    )
    .unwrap();

    for version in ["8.2", "8.3", "8.4", "8.5"] {
        let output = elephc_cli_command(&dir)
            .arg("--target")
            .arg("wasm32-wasi")
            .arg("--php-version")
            .arg(version)
            .arg(&php_path)
            .output()
            .expect("failed to compile strict equality to WASM");
        assert!(
            output.status.success(),
            "PHP {version} strict equality compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let run = Command::new("wasmer")
            .arg("run")
            .arg(dir.join("main.wasm"))
            .current_dir(&dir)
            .output()
            .expect("failed to run strict equality under Wasmer");
        assert!(
            run.status.success(),
            "PHP {version} strict equality trapped: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let expected = format!("{}{}{}", "1,".repeat(16), ",".repeat(7), "1,1,1,");
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected);
        assert!(
            run.stderr.is_empty(),
            "PHP {version}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the string-shaping builtins reproduce php-src byte for byte.
///
/// The samples pin what a naive implementation gets wrong. `ucwords` treats VERTICAL TAB as a
/// word delimiter but not `-`, `_` or `.`; `trim`'s default set includes NUL and vertical tab,
/// while an explicitly EMPTY charlist strips nothing. `strcmp` reports the raw UNSIGNED byte
/// distance at the first mismatch — -32 for `ABC` against `abc`, 254 for `\xff` against `\x01` —
/// but normalizes a pure length difference to +/-1. `substr` answers the empty string rather than
/// false for every out-of-range case, a negative offset counts from the end and saturates, and a
/// negative length names an end offset from the right.
#[test]
fn test_cli_wasm_string_shaping_builtins_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_string_shaping");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function t(string $s): void {
    echo bin2hex($s), "|", bin2hex(ucfirst($s)), "|", bin2hex(lcfirst($s)), "|", bin2hex(ucwords($s)),
         "|", bin2hex(trim($s)), "|", bin2hex(ltrim($s)), "|", bin2hex(rtrim($s)), "\n";
}
t(""); t("a"); t("abc"); t("ABC"); t("hello world  foo"); t(" \t x \n "); t("\x00\x0bz\x0b\x00"); t("h\xc3\xa9llo"); t("123abc");
t("a\tb\nc\rd\x0ce\x0bf g"); t("a-b_c.d");
function c(string $a, string $b): void { echo strcmp($a, $b), "|", strcasecmp($a, $b), "\n"; }
c("a","a"); c("a","b"); c("b","a"); c("","a"); c("a",""); c("",""); c("abc","abd"); c("ABC","abc");
c("a","A"); c("abc","ab"); c("\xff","\x01"); c("abcd","a"); c("ab","abcdefgh"); c("Z","a"); c("_","a");
function s2(string $x, int $o): void { echo bin2hex(substr($x, $o)), "\n"; }
function s3(string $x, int $o, int $n): void { echo bin2hex(substr($x, $o, $n)), "\n"; }
s2("hello",0); s2("hello",2); s2("hello",-2); s2("hello",5); s2("hello",6); s2("hello",-9); s2("",0); s2("",3);
s3("hello",1,3); s3("hello",1,-1); s3("hello",-3,2); s3("hello",0,-5); s3("hello",0,-9); s3("hello",2,0); s3("hello",2,99); s3("hello",-2,-1);
function tc(string $x, string $cl): void { echo bin2hex(trim($x,$cl)), "|", bin2hex(ltrim($x,$cl)), "|", bin2hex(rtrim($x,$cl)), "\n"; }
tc("xxhelloxx","x"); tc("abcHELLOcba","abc"); tc("hello",""); tc("aaa","a");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the shaping builtins to WASM");
    assert!(
        output.status.success(),
        "shaping builtin compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the shaping builtins under Node");
    assert!(
        run.status.success(),
        "shaping builtins trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "||||||\n",
            "61|41|61|41|61|61|61\n",
            "616263|416263|616263|416263|616263|616263|616263\n",
            "414243|414243|614243|414243|414243|414243|414243\n",
            "68656c6c6f20776f726c642020666f6f|48656c6c6f20776f726c642020666f6f|68656c6c6f20776f726c642020666f6f|48656c6c6f20576f726c642020466f6f|68656c6c6f20776f726c642020666f6f|68656c6c6f20776f726c642020666f6f|68656c6c6f20776f726c642020666f6f\n",
            "20092078200a20|20092078200a20|20092078200a20|20092058200a20|78|78200a20|20092078\n",
            "000b7a0b00|000b7a0b00|000b7a0b00|000b5a0b00|7a|7a0b00|000b7a\n",
            "68c3a96c6c6f|48c3a96c6c6f|68c3a96c6c6f|48c3a96c6c6f|68c3a96c6c6f|68c3a96c6c6f|68c3a96c6c6f\n",
            "313233616263|313233616263|313233616263|313233616263|313233616263|313233616263|313233616263\n",
            "6109620a630d640c650b662067|4109620a630d640c650b662067|6109620a630d640c650b662067|4109420a430d440c450b462047|6109620a630d640c650b662067|6109620a630d640c650b662067|6109620a630d640c650b662067\n",
            "612d625f632e64|412d625f632e64|612d625f632e64|412d625f632e64|612d625f632e64|612d625f632e64|612d625f632e64\n",
            "0|0\n",
            "-1|-1\n",
            "1|1\n",
            "-1|-1\n",
            "1|1\n",
            "0|0\n",
            "-1|-1\n",
            "-32|0\n",
            "32|0\n",
            "1|1\n",
            "254|254\n",
            "1|1\n",
            "-1|-1\n",
            "-7|25\n",
            "-2|-2\n",
            "68656c6c6f\n",
            "6c6c6f\n",
            "6c6f\n",
            "\n",
            "\n",
            "68656c6c6f\n",
            "\n",
            "\n",
            "656c6c\n",
            "656c6c\n",
            "6c6c\n",
            "\n",
            "\n",
            "\n",
            "6c6c6f\n",
            "6c\n",
            "68656c6c6f|68656c6c6f7878|787868656c6c6f\n",
            "48454c4c4f|48454c4c4f636261|61626348454c4c4f\n",
            "68656c6c6f|68656c6c6f|68656c6c6f\n",
            "||\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `strpos` and PHP's `===` against a runtime-tagged value.
///
/// These belong in one test because neither is usable without the other: `strpos` answers
/// `int|false`, which EIR carries as a tagged `Mixed` cell, and the whole point of the idiom
/// `strpos($h, $n) === false` is that it separates a match at OFFSET ZERO from a miss. Boxing the
/// miss as an int zero, or comparing the cell by storage rather than by tag, gets that backwards.
///
/// The tagged comparison is then exercised against every concrete type it admits. The float cases
/// are the ones a bit-for-bit payload comparison fails: `NAN === NAN` is false and
/// `0.0 === -0.0` is true. `null` is the other, because an unboxed null literal carries a
/// sentinel while an absent cell reads as zero, so only the tag can decide it.
#[test]
fn test_cli_wasm_strpos_and_tagged_strict_equality_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_strpos_strict");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function f(string $h, string $n): void {
    $p = strpos($h, $n);
    if ($p === false) { echo "F"; } else { echo "@"; echo $p; }
    echo "|";
}
f("abcabc","b"); f("abcabc","z"); f("abcabc",""); f("","a"); f("",""); echo "\n";
f("abcabc","B"); f("aXbXc","X"); f("abcabc","bc"); f("abcabc","abcabc"); f("abcabc","abcabcd"); echo "\n";
f("abc","a"); f("abc","c"); f("aaa","aa"); f("\x00\x01\x02","\x01"); f("h\xc3\xa9llo","\xc3\xa9"); echo "\n";
function g(string $h, string $n): void { echo strpos($h, $n) !== false ? "Y" : "N"; }
g("abc","a"); g("abc","z"); g("abc",""); echo "\n";
function probe(mixed $m): void {
    echo $m === 1 ? "i1" : "-";
    echo $m === "a" ? "sa" : "-";
    echo $m === true ? "T" : "-";
    echo $m === null ? "N" : "-";
    echo $m === 1.5 ? "f" : "-";
    echo $m === 0 ? "i0" : "-";
    echo $m === false ? "F" : "-";
    echo $m === "" ? "se" : "-";
    echo $m !== 1 ? "!i1" : "==";
    echo "|";
}
probe(1); probe("a"); probe(true); probe(null); probe(1.5); probe(0); probe(false); probe(""); probe(1.0); probe("A");
echo "\n";
function edge(mixed $m): void {
    echo $m === 0.0 ? "z" : "-";
    echo $m === -0.0 ? "nz" : "-";
    echo $m === NAN ? "nan" : "-";
    echo $m === INF ? "inf" : "-";
    echo $m === PHP_INT_MAX ? "max" : "-";
    echo "|";
}
edge(0.0); edge(-0.0); edge(NAN); edge(INF); edge(PHP_INT_MAX); edge(0);
echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile strpos and tagged equality to WASM");
    assert!(
        output.status.success(),
        "strpos/tagged equality compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run strpos and tagged equality under Node");
    assert!(
        run.status.success(),
        "strpos/tagged equality trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own output for the same program.
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "@1|F|@0|F|@0|\n",
            "F|@1|@1|@0|F|\n",
            "@0|@2|@0|@1|@1|\n",
            "YNY\n",
            "i1-------==|-sa------!i1|--T-----!i1|---N----!i1|----f---!i1|-----i0--!i1|------F-!i1|-------se!i1|--------!i1|--------!i1|\n",
            "znz---|znz---|-----|---inf-|----max|-----|\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `strrpos` finds the RIGHTMOST match and answers php-src's `int|false`.
///
/// Scanning right to left is what makes overlapping matches resolve to the last one —
/// `strrpos("aaa", "aa")` is 1, not 0 — and an empty needle answers the position just past the
/// end rather than zero, so `strrpos("abcabc", "")` is 6. Only the two-argument form is lowered:
/// the offset form's rule is NOT the mirror of `strpos`'s, since a negative offset there bounds
/// where the match may START counted from the end.
#[test]
fn test_cli_wasm_strrpos_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_strrpos");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function f(string $h, string $n): void {
    $p = strrpos($h, $n);
    if ($p === false) { echo "F"; } else { echo "@"; echo $p; }
    echo "|";
}
f("abcabc","b"); f("abcabc","z"); f("abcabc",""); f("","a"); f("",""); echo "\n";
f("abcabc","bc"); f("abcabc","abcabc"); f("aaa","aa"); f("abc","c"); f("abc","a"); echo "\n";
f("abcabc","abcabcd"); f("h\xc3\xa9llo","\xc3\xa9"); f("\x00\x01\x00","\x00"); f("aXbXc","X"); echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile strrpos to WASM");
    assert!(
        output.status.success(),
        "strrpos compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run strrpos under Node");
    assert!(
        run.status.success(),
        "strrpos trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"@4|F|@6|F|@0|\n".as_slice(),
        b"@4|@0|@1|@2|@0|\n".as_slice(),
        b"F|@1|@2|@3|\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `strstr` reproduces php-src in both arities, including its `string|false`.
///
/// The result is a REGION of the haystack — from the match to the end, or from the start up to
/// the match when `$before_needle` is true — so the two arities return different halves of the
/// same scan rather than one being a default of the other. An empty needle matches at offset 0,
/// which makes `strstr($h, "")` the whole string and its `before` form empty; a needle that is
/// absent gives false in BOTH arities. Binary samples are included because boxing under the
/// string tag persists a copy of the region rather than aliasing the source.
#[test]
fn test_cli_wasm_strstr_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_strstr");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function f(string $h, string $n): void {
    $r = strstr($h, $n);
    if ($r === false) { echo "F"; } else { echo "[", $r, "]"; }
    echo "|";
}
function b(string $h, string $n): void {
    $r = strstr($h, $n, true);
    if ($r === false) { echo "F"; } else { echo "[", $r, "]"; }
    echo "|";
}
f("abcdef","cd"); f("abcdef","z"); f("abcdef",""); f("","a"); f("abcdef","a"); f("abcdef","f"); f("abcabc","bc"); echo "\n";
b("abcdef","cd"); b("abcdef","z"); b("abcdef",""); b("","a"); b("abcdef","a"); b("abcdef","f"); b("abcabc","bc"); echo "\n";
f("h\xc3\xa9llo","\xc3\xa9"); b("h\xc3\xa9llo","\xc3\xa9"); f("\x00\x01\x02","\x01"); b("\x00\x01\x02","\x01"); echo "\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile strstr to WASM");
    assert!(
        output.status.success(),
        "strstr compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run strstr under Node");
    assert!(
        run.status.success(),
        "strstr trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program. A byte literal rather than a `str`,
    // because the samples carry bytes no Rust string literal can hold.
    let expected: Vec<u8> = [
        b"[cdef]|F|[abcdef]|F|[abcdef]|[f]|[bcabc]|\n".as_slice(),
        b"[ab]|F|[]|F|[]|[abcde]|[a]|\n".as_slice(),
        b"[\xc3\xa9llo]|[h]|[\x01\x02]|[\x00]|\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies thrown exceptions select the matching `catch` clause and reach the right frame.
///
/// Runs the compiled module under Node's WASI, which implements the Core WebAssembly exception
/// proposal; the expected output is php-src's own for the same program. Skipped when no Node is
/// installed, so `test_cli_wasm_try_catch_lowers_to_core_exception_forms` remains the assertion
/// that always runs.
#[test]
fn test_cli_wasm_try_catch_dispatch_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_try_catch_dispatch");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
class AlphaError extends Exception {
}

class BetaError extends Exception {
}

function pick(int $n): void {
    if ($n === 1) {
        throw new AlphaError();
    }
    if ($n === 2) {
        throw new BetaError();
    }
    echo "none\n";
}

foreach ([0, 1, 2] as $n) {
    try {
        pick($n);
        echo "no throw\n";
    } catch (AlphaError $e) {
        echo "alpha\n";
    } catch (BetaError $e) {
        echo "beta\n";
    }
}

try {
    try {
        throw new AlphaError();
    } catch (BetaError $e) {
        echo "inner-wrong\n";
    }
} catch (AlphaError $e) {
    echo "outer-right\n";
}

echo "end\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile catch dispatch to WASM");
    assert!(
        output.status.success(),
        "catch dispatch compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run catch dispatch under Node");
    // Node without exception support fails to compile the module rather than misbehaving;
    // treat that as "no capable host" rather than a lowering failure.
    if !run.status.success()
        && String::from_utf8_lossy(&run.stderr).contains("CompileError")
    {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    assert!(
        run.status.success(),
        "catch dispatch trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5's own output for the same program.
    let expected = concat!(
        "none\n",
        "no throw\n",
        "alpha\n",
        "beta\n",
        "outer-right\n",
        "end\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies PHP `try`/`catch`/`throw` lowers to the Core WebAssembly exception forms.
///
/// The shapes asserted here are the whole of the design: one module-level `tag` carrying the
/// exception object pointer, a `try_table` wrapping the dispatch loop, a `throw` at the raise
/// site, and a landing pad that turns the catch into an ordinary dispatch-state transition.
/// Asserting on the emitted WAT rather than on program output keeps this test meaningful on a
/// machine with no exceptions-capable host installed.
#[test]
fn test_cli_wasm_try_catch_lowers_to_core_exception_forms() {
    let dir = make_cli_test_dir("elephc_cli_wasm_try_catch_forms");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
class Boom extends Exception {
}

function risky(int $n): void {
    if ($n < 0) {
        throw new Boom();
    }
    echo "ok\n";
}

try {
    risky(1);
    risky(-1);
} catch (Boom $e) {
    echo "caught\n";
}
echo "done\n";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile try/catch to WASM");
    assert!(
        output.status.success(),
        "try/catch compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let wat = fs::read_to_string(dir.join("main.wat")).expect("missing emitted WAT");
    assert!(
        wat.contains("(tag $__php_exc (param i32))"),
        "expected the PHP exception tag: {wat}"
    );
    assert!(
        wat.contains("(try_table (catch $__php_exc $__caught)"),
        "expected the dispatch loop to be guarded: {wat}"
    );
    assert!(
        wat.contains("throw $__php_exc"),
        "expected the raise site to throw the tag: {wat}"
    );
    assert!(
        wat.contains("global.set $__exc_value"),
        "expected the landing pad to publish the caught exception: {wat}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the byte-mapping string transforms match php-src.
///
/// Since PHP 8.2 `strtoupper` and `strtolower` are locale-independent and touch `A-Z` / `a-z`
/// only, so a byte outside that range comes back unchanged; `strrev` reverses BYTES. Every
/// expected line is php-src 8.5's own output for the same program.
#[test]
fn test_cli_wasm_unary_string_transforms_match_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_unary_strings");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function t(string $s): void {
    echo strtoupper($s), "|", strtolower($s), "|", strrev($s), "\n";
}
t("aBc1-z");
t("");
t("a");
t("Hello, World!");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the string transforms to WASM");
    assert!(
        output.status.success(),
        "string transform compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the string transforms under Node");
    assert!(
        run.status.success(),
        "string transforms trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        concat!(
            "ABC1-Z|abc1-z|z-1cBa\n",
            "||\n",
            "A|a|a\n",
            "HELLO, WORLD!|hello, world!|!dlroW ,olleH\n",
        )
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies an exception nobody catches is PHP's fatal, not an escape into the host.
///
/// A WebAssembly exception that unwinds out of `_start` would surface as a host-level crash with
/// no PHP diagnostic at all, so `main` is guarded even when it contains no `catch`. The exit
/// status is php-src's 255. The message text is deliberately not compared: reproducing PHP's
/// `Uncaught Exception: <message> in <file>:<line>` needs the built-in Throwable accessors,
/// which this target does not lower yet.
#[test]
fn test_cli_wasm_uncaught_exception_is_a_php_fatal() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_uncaught_exception");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        "<?php\necho \"before\\n\";\nthrow new Exception();\n",
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the uncaught throw to WASM");
    assert!(
        output.status.success(),
        "uncaught throw compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the uncaught throw under Node");
    if String::from_utf8_lossy(&run.stderr).contains("CompileError") {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "before\n",
        "output before the throw must still be flushed"
    );
    assert_eq!(
        run.status.code(),
        Some(255),
        "an uncaught PHP exception exits 255: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// An uncaught `throw` ends in the `throw` terminator. The program is the one
/// `test_cli_wasm_uncaught_exception_is_a_php_fatal` runs; this pins that its EIR holds the
/// terminator the inventory cites it for (the run itself needs a Node with exnref, so a host
/// that cannot compile the module skips the execution half).
///
/// Reaches `Terminator::Throw`.
#[test]
fn test_cli_wasm_uncaught_throw_emits_the_throw_terminator() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_throw");
    let source = "<?php\necho \"before\\n\";\nthrow new Exception();\n";
    let tokens = wasm_inventory_eir_tokens(&dir, "throw.php", source);
    assert!(tokens.contains("throw"), "{tokens:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// A `match` with no matching arm ends in the `fatal` terminator: output before it is flushed
/// and the process exits 255 like php-src's uncaught `UnhandledMatchError`.
///
/// Reaches `Terminator::Fatal`. php-src names the error class and the unmatched value; this
/// backend writes a fixed `unhandled match case`, so only the text they share is compared.
#[test]
fn test_cli_wasm_unmatched_match_is_a_fatal_like_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_fatal");
    let source = "<?php\n$k = $argc;\necho \"before\\n\";\necho match ($k) { 5 => \"five\", 6 => \"six\" };\necho \"after\\n\";\n";
    let (stdout, stderr, code) =
        wasm_inventory_run(&dir, "fatal.php", source, &[], &["fatal"]);
    assert_eq!(code, Some(255), "{stderr}");
    assert_eq!(stdout, "before\n");
    assert!(
        stderr.to_lowercase().contains("unhandled match case"),
        "{stderr}"
    );
    if let Some(php) = wasm_inventory_php_stdout(&dir, "fatal.php") {
        assert!(
            php.starts_with("before\n") && php.to_lowercase().contains("unhandled match case"),
            "php -n disagrees: {php}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Proves the cycle collector actually reclaims a cycle, by watching memory not grow.
///
/// Two objects pointing at each other keep each other's refcount above zero forever, so
/// refcounting alone can never free them — this is the one shape on this target that needs
/// `__rt_gc_collect_cycles`, which `unset(...)` reaches. Measured: with the collector
/// neutralized the loop grows 50 pages over its declared memory; with it, 2 — exactly what
/// the same loop grows when the cycle is not formed at all. The program prints the right
/// answer either way, which is why this watches memory rather than output.
#[test]
fn test_cli_wasm_unset_collects_reference_cycles() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_gc_cycle");
    let runner_src = r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(readFileSync(process.argv[2])),
  wasi.getImportObject(),
);
const code = wasi.start(instance);
console.error(`pages=${instance.exports.memory.buffer.byteLength / 65536}`);
process.exitCode = code;
"#;
    let runner = dir.join("run.mjs");
    fs::write(&runner, runner_src).unwrap();

    // The control forms no cycle, so refcounting alone frees both nodes. Anything the cycle
    // case grows BEYOND it is a cycle the collector failed to reclaim.
    //
    // That comparison is the whole assertion, and it is deliberately not a page CONSTANT: the
    // growth is measured over the module's DECLARED initial memory, which moves whenever the
    // backend's static data does — a literal added for an unrelated diagnostic would fail a
    // hardcoded number while proving nothing about the collector.
    let bodies = [
        ("no cycle", ""),
        ("cycle", "$b->next = $a;"),
    ];
    let mut growth = Vec::new();
    for (label, link_back) in bodies {
        let php_path = dir.join("main.php");
        fs::write(
            &php_path,
            format!(
                "<?php\nclass Node {{ public ?Node $next = null; }}\n\
                 $sum = 0;\n\
                 foreach (range(1, 20000) as $i) {{\n\
                 \x20   $a = new Node();\n\
                 \x20   $b = new Node();\n\
                 \x20   $a->next = $b;\n\
                 \x20   {link_back}\n\
                 \x20   $sum = $sum + 1;\n\
                 \x20   unset($a);\n\
                 \x20   unset($b);\n\
                 }}\n\
                 if ($sum === 20000) {{ echo \"ok\\n\"; }}\n"
            ),
        )
        .unwrap();

        for extra in [vec!["--emit-asm"], vec![]] {
            let mut command = elephc_cli_command(&dir);
            command.arg("--target").arg("wasm32-wasi");
            for flag in extra {
                command.arg(flag);
            }
            let output = command
                .arg(&php_path)
                .output()
                .unwrap_or_else(|error| panic!("{label}: failed to invoke elephc: {error}"));
            assert!(
                output.status.success(),
                "{label} failed to compile: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let run = node_command()
            .arg("--no-warnings")
            .arg(&runner)
            .arg(dir.join("main.wasm"))
            .current_dir(&dir)
            .output()
            .unwrap_or_else(|error| panic!("{label}: failed to run under Node: {error}"));
        assert!(
            run.status.success(),
            "{label} trapped: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(run.stdout, b"ok\n", "{label} printed the wrong thing");

        let stderr = String::from_utf8_lossy(&run.stderr);
        let final_pages: usize = stderr
            .split("pages=")
            .nth(1)
            .and_then(|rest| rest.trim().parse().ok())
            .unwrap_or_else(|| panic!("{label}: the runner reported no page count"));
        let wat = fs::read_to_string(dir.join("main.wat")).expect("the WAT was written");
        let initial_pages: usize = wat
            .split("(memory (export \"memory\") ")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or_else(|| panic!("{label}: the module declares no initial memory"));

        // The `range` array itself (20000 * 8 bytes) is what both cases allocate, and it is a
        // handful of pages — a leaked node per iteration would be hundreds.
        let grew = final_pages - initial_pages;
        assert!(
            grew <= 4,
            "{label}: 20000 iterations grew memory by {grew} pages over the declared \
             {initial_pages}, which is far more than the range array alone"
        );
        growth.push((label, grew));
    }

    let [(control_label, control), (cycle_label, cycle)] = growth.as_slice() else {
        panic!("both bodies must have been measured");
    };
    assert!(
        cycle <= control,
        "{cycle_label} grew {cycle} pages against {control_label}'s {control}: the cycle the \
         control does not form was not reclaimed"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Truthiness, type predicates, null, float-to-string, string offsets, `print`, `unset`, and the
/// `@` operator match php-src.
///
/// Reaches `const_null`, `is_truthy`, `type_predicate`, `f_to_str`, `str_char_at`, `print_value`,
/// `error_suppress_begin`, `error_suppress_end`, `unset_local` and the `TaggedScalar` storage
/// the nullable integer takes.
#[test]
fn test_cli_wasm_value_tests_and_suppression_match_php() {
    if node_missing_skips_test() {
        return;
    }
    let dir = make_cli_test_dir("elephc_cli_wasm_inventory_value_tests");
    wasm_inventory_expect_php_output(
        &dir,
        "value_tests.php",
        r#"<?php
class Foo { public $v = null; }
$k = $argc;
$n = $k > 5 ? 1 : null;
if ($n) { echo "t"; } else { echo "f"; }
echo is_int($k) ? "I" : "x", is_string($k) ? "S" : "x", is_null($n) ? "N":"x";
echo Foo::class, "\n";
$f = 1.5 * $k; echo "v=$f\n";
$s = "abc"; echo $s[$k], "\n";
$u = 5; unset($u);
print "p\n";
$arr = [1];
$r = @$arr[5];
echo "done\n";
"#,
        &[
            Op::ConstNull,
            Op::IsTruthy,
            Op::TypePredicate,
            Op::FToStr,
            Op::StrCharAt,
            Op::PrintValue,
            Op::ErrorSuppressBegin,
            Op::ErrorSuppressEnd,
            Op::UnsetLocal,
        ],
        &["TaggedScalar"],
        "fIxNFoo\nv=1.5\nb\np\ndone\n",
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the wall clock answers php's shapes, under Node.
///
/// A clock cannot be pinned to a value, so every assertion here is about SHAPE or about two
/// readings agreeing with each other — which is also why the same program is run under php and
/// the two outputs compared: they read different clocks a moment apart and must still say the
/// same things about them.
///
/// The string form is the part worth pinning exactly. `microtime()` with no argument is not a
/// rendering of the float: php answers `"0.17535200 1789824612"` — the fraction to EIGHT digits
/// zero-padded, a space, then whole seconds — so its length is 21 for any timestamp of ten
/// digits, the space sits at offset 10, and a clock landing exactly on a second still shows
/// `0.00000000`. Measured on php-src 8.5.10.
///
/// `time()` was the single most cited blocker in the example corpus, at nineteen. Nothing
/// about it needed implementing: WASI Preview 1 has `clock_time_get`, and this target had
/// simply never declared the import.
#[test]
fn test_cli_wasm_wall_clock_matches_php() {
    let dir = make_cli_test_dir("elephc_cli_wasm_clock");
    let php_path = dir.join("main.php");
    fs::write(&php_path, CLOCK_PROBE).unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile the clock probe");
    assert!(
        output.status.success(),
        "clock probe failed to compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    if node_missing_skips_test() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();
    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run the clock probe under Node");
    let expected = concat!(
        "time_is_int=y\n",
        "time_plausible=y\n",
        "float_is_float=y\n",
        "float_near_time=y\n",   // the two calls read the same clock
        "string_is_string=y\n",
        "string_len=21\n",       // `0.` + 8 digits + ` ` + 10 digits
        "string_head=0.\n",
        "string_space_at=10\n",
        "parts=2\n",
        "secs_match=y\n",        // and the string's seconds agree with `time()`
        "frac_digits=8\n",       // fixed width, so a whole second still shows 0.00000000
        "nondecreasing=y\n",
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), expected);

    // php-src reads a different clock a moment later and must still say all the same things.
    let php = Command::new("php")
        .arg("-n")
        .arg(&php_path)
        .current_dir(&dir)
        .output();
    // The pinned text above is the assertion; php-src confirms it where a host has php. CI's
    // Linux containers do not, and a missing php is not a failure of this target.
    if let Some(php) = php.ok().filter(|php| php.status.success()) {
        assert_eq!(
            String::from_utf8_lossy(&php.stdout),
            expected,
            "php-src and the WASI clock disagree about the shapes"
        );
    }

    // Sleeping belongs to the same clock family now: `poll_oneoff` blocks the host on a clock
    // subscription — a real sleep, not a busy wait — so the probe compiles. The dedicated
    // `test_cli_wasm_sleep_blocks_like_php` test asserts the runtime behaviour.
    fs::write(&php_path, "<?php\nusleep(1000);\necho \"slept\";\n").unwrap();
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to run the usleep probe");
    assert!(
        output.status.success(),
        "usleep is served through poll_oneoff: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `wordwrap` reproduces php-src's in-place line breaking.
///
/// The transform REPLACES a space with the break rather than inserting one, so the result has the
/// same length as the subject. That is why `wordwrap("a ", 1)` is `"a\n"` — the trailing space
/// becomes the break — and why a word longer than the width is left whole: with no space to
/// consume, there is nowhere to break without growing the string.
///
/// Consecutive spaces are where a plausible implementation diverges. `wordwrap("a  b", 1)` is
/// `"a\n b"` but `wordwrap("a  b", 2)` is `"a \nb"`: the break lands on whichever space first
/// reaches the width, and the other survives as content. A width of zero or less is not an error.
///
/// The algorithm was derived from php-src's fast path and checked against 400 random subjects
/// over the alphabet `{a, b, space, newline}` before any of it was written in WAT.
#[test]
fn test_cli_wasm_wordwrap_matches_php() {
    if node_missing_skips_test() {
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_wasm_wordwrap");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function w(string $s, int $n): void { echo "[", wordwrap($s, $n), "]|[", wordwrap($s, $n), "]\n"; }
function w1(string $s): void { echo "[", wordwrap($s), "]\n"; }
w("The quick brown fox", 10); w("The quick brown fox", 1); w("abcdefghij", 3);
w("a b c d e", 3); w("", 5); w("short", 99); w("aa bb cc", 5); w("  lead", 3);
w("a  b", 1); w("a  b", 2); w("a ", 1); w("  ", 1); w("x  ", 2);
w("one two\nthree four", 5); w("a b c", 0);
w1("a b c"); w1("");
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg(&php_path)
        .output()
        .expect("failed to compile wordwrap to WASM");
    assert!(
        output.status.success(),
        "wordwrap compilation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let runner = dir.join("run.mjs");
    fs::write(
        &runner,
        r#"import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", args: ["m"], env: {}, returnOnExit: true });
const bytes = readFileSync(process.argv[2]);
const instance = await WebAssembly.instantiate(
  await WebAssembly.compile(bytes),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
"#,
    )
    .unwrap();

    let run = node_command()
        .arg("--no-warnings")
        .arg(&runner)
        .arg(dir.join("main.wasm"))
        .current_dir(&dir)
        .output()
        .expect("failed to run wordwrap under Node");
    assert!(
        run.status.success(),
        "wordwrap trapped: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    // php-src 8.5.6's own bytes for the same program.
    let expected: Vec<u8> = [
        b"[The quick\n".as_slice(),
        b"brown fox]|[The quick\n".as_slice(),
        b"brown fox]\n".as_slice(),
        b"[The\n".as_slice(),
        b"quick\n".as_slice(),
        b"brown\n".as_slice(),
        b"fox]|[The\n".as_slice(),
        b"quick\n".as_slice(),
        b"brown\n".as_slice(),
        b"fox]\n".as_slice(),
        b"[abcdefghij]|[abcdefghij]\n".as_slice(),
        b"[a b\n".as_slice(),
        b"c d\n".as_slice(),
        b"e]|[a b\n".as_slice(),
        b"c d\n".as_slice(),
        b"e]\n".as_slice(),
        b"[]|[]\n".as_slice(),
        b"[short]|[short]\n".as_slice(),
        b"[aa bb\n".as_slice(),
        b"cc]|[aa bb\n".as_slice(),
        b"cc]\n".as_slice(),
        b"[ \n".as_slice(),
        b"lead]|[ \n".as_slice(),
        b"lead]\n".as_slice(),
        b"[a\n".as_slice(),
        b" b]|[a\n".as_slice(),
        b" b]\n".as_slice(),
        b"[a \n".as_slice(),
        b"b]|[a \n".as_slice(),
        b"b]\n".as_slice(),
        b"[a\n".as_slice(),
        b"]|[a\n".as_slice(),
        b"]\n".as_slice(),
        b"[ \n".as_slice(),
        b"]|[ \n".as_slice(),
        b"]\n".as_slice(),
        b"[x \n".as_slice(),
        b"]|[x \n".as_slice(),
        b"]\n".as_slice(),
        b"[one\n".as_slice(),
        b"two\n".as_slice(),
        b"three\n".as_slice(),
        b"four]|[one\n".as_slice(),
        b"two\n".as_slice(),
        b"three\n".as_slice(),
        b"four]\n".as_slice(),
        b"[a\n".as_slice(),
        b"b\n".as_slice(),
        b"c]|[a\n".as_slice(),
        b"b\n".as_slice(),
        b"c]\n".as_slice(),
        b"[a b c]\n".as_slice(),
        b"[]\n".as_slice(),
    ]
    .concat();
    assert_eq!(run.stdout, expected);

    let _ = fs::remove_dir_all(&dir);
}
