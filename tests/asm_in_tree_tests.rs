//! Purpose:
//! End-to-end tests of the CLI's assembler selection on macOS AArch64: the in-tree assembler
//! is the default, `ELEPHC_ASM=system` bypasses it, and `ELEPHC_ASM_VERIFY=1` cross-checks it
//! against `as`.
//!
//! Called from:
//! - `cargo test --test integration asm_in_tree_tests::` through Rust's test harness.
//!
//! Key details:
//! - Each test runs the elephc CLI (CARGO_BIN_EXE_elephc) in an isolated temp dir with its own
//!   runtime cache directory, so the runtime object is assembled by the run under test.
//! - `ELEPHC_ASM_TRACE=<file>` is the evidence: one tab-separated line per in-tree success
//!   (`ok`), fallback (`fallback`) or verified pair (`verified-exact`/`verified-normalized`).
//! - No timing is asserted.

#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Creates an isolated temp dir unique across parallel test threads/processes.
fn make_test_dir(prefix: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Resolves the elephc CLI binary path.
fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut path = std::env::current_exe().expect("failed to resolve current test binary");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        path.join("elephc").display().to_string()
    })
}

/// Builds `<?php echo "in-tree\n";` with the given environment and returns the trace lines and
/// the program's stdout.
fn build_and_run(prefix: &str, env: &[(&str, &str)]) -> (Vec<String>, String) {
    build_source_and_run(prefix, "<?php echo \"in-tree\\n\";\n", env)
}

/// Builds `php_source` as `hello.php` with the given environment and returns the trace lines
/// and the program's stdout.
fn build_source_and_run(prefix: &str, php_source: &str, env: &[(&str, &str)]) -> (Vec<String>, String) {
    let dir = make_test_dir(prefix);
    let source = dir.join("hello.php");
    fs::write(&source, php_source).unwrap();
    let trace = dir.join("trace.tsv");
    let mut command = Command::new(elephc_bin());
    command
        .arg("build")
        .arg(&source)
        .current_dir(&dir)
        .env("ELEPHC_RUNTIME_CACHE_DIR", dir.join("runtime-cache"))
        .env("ELEPHC_ASM_TRACE", &trace)
        .env_remove("ELEPHC_ASM")
        .env_remove("ELEPHC_ASM_VERIFY");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().expect("run elephc");
    assert!(
        output.status.success(),
        "build failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let run = Command::new(Path::new(&dir).join("hello")).output().expect("run the program");
    assert!(run.status.success());
    let lines = fs::read_to_string(&trace)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
    let _ = fs::remove_dir_all(&dir);
    (lines, stdout)
}

/// By default the user object is assembled in process, and the program runs.
#[test]
fn the_user_object_is_assembled_in_process_by_default() {
    let (trace, stdout) = build_and_run("asm_default", &[]);
    assert_eq!(stdout, "in-tree\n");
    assert!(
        trace.iter().any(|line| line.starts_with("ok\t") && line.ends_with("hello.s")),
        "no in-tree assembly of the user listing in {trace:?}"
    );
}

/// `ELEPHC_ASM=system` leaves the in-tree assembler out entirely.
#[test]
fn elephc_asm_system_bypasses_the_in_tree_assembler() {
    let (trace, stdout) = build_and_run("asm_system", &[("ELEPHC_ASM", "system")]);
    assert_eq!(stdout, "in-tree\n");
    assert!(trace.is_empty(), "the in-tree assembler ran: {trace:?}");
}

/// `ELEPHC_ASM_VERIFY=1` assembles the user object both ways, compares them, and the build
/// still produces a working program.
#[test]
fn verify_mode_compares_the_user_object_with_the_system_assembler() {
    let (trace, stdout) = build_and_run("asm_verify", &[("ELEPHC_ASM_VERIFY", "1")]);
    assert_eq!(stdout, "in-tree\n");
    assert!(
        trace.iter().any(|line| line.starts_with("verified-") && line.ends_with("hello.s")),
        "the user object was not verified: {trace:?}"
    );
    assert!(!trace.iter().any(|line| line.starts_with("MISMATCH")), "{trace:?}");
}

/// Strings holding `;` and `//` (plain, heredoc, `printf` format, single-quoted) are not cut like
/// comments: with `ELEPHC_ASM_VERIFY=1` the user object matches `as` and the output is what php
/// prints for the same program.
#[test]
fn comment_markers_inside_strings_survive_verification() {
    let source = "<?php\n\
$a = \"a;b//c\";\n\
echo $a, \"\\n\";\n\
$h = <<<TXT\n\
mix ';' \"//\" end\n\
TXT;\n\
echo $h, \"\\n\";\n\
printf(\"%s;%d//\\n\", \"x\", 7);\n\
echo 'single ; // \\'q\\'', \"\\n\";\n\
echo strlen($a) . \";\" . \"//\" . \"\\n\";\n";
    let (trace, stdout) = build_source_and_run("asm_markers", source, &[("ELEPHC_ASM_VERIFY", "1")]);
    assert_eq!(stdout, "a;b//c\nmix ';' \"//\" end\nx;7//\nsingle ; // 'q'\n6;//\n");
    assert!(
        trace.iter().any(|line| line.starts_with("verified-") && line.ends_with("hello.s")),
        "the user object was not verified: {trace:?}"
    );
    assert!(!trace.iter().any(|line| line.starts_with("MISMATCH")), "{trace:?}");
}
