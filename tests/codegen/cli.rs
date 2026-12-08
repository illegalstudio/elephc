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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
}

/// `check` analyzes without codegen, legacy option-first invocations get the rewritten
/// command, and `--help` still wins in any position.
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

    let _ = fs::remove_dir_all(&dir);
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
    let _ = fs::remove_dir_all(&dir);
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

        let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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
    let _ = fs::remove_dir_all(&dir);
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
    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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

    let _ = fs::remove_dir_all(&dir);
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
        let _ = fs::remove_dir_all(&dir);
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
    let _ = fs::remove_dir_all(&dir);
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
    let _ = fs::remove_dir_all(&dir);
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
