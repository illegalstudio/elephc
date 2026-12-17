//! The CLI's end-of-build teardown.

use crate::support::*;

/// Microseconds of the `[elephc-teardown] <label> at=<n>` trace line, and its position.
fn mark(stderr: &str, label: &str) -> (usize, u128) {
    stderr
        .lines()
        .enumerate()
        .find_map(|(line, text)| {
            let rest = text.strip_prefix("[elephc-teardown] ")?.strip_prefix(label)?;
            let at = rest.strip_prefix(" at=")?.trim().parse::<u128>().ok()?;
            Some((line, at))
        })
        .unwrap_or_else(|| panic!("no `{label}` teardown mark:\n{stderr}"))
}

/// A CLI build frees its large codegen state (the shared wrapper state, the data section) before
/// the late passes, so nothing is left for the end of the build to walk, and the time from the
/// written output to the joined compiler thread stays small. Tearing that state down at the end
/// of the build cost about 7 s of the Symfony demo's single-core build. The program still
/// compiles and runs as php does.
#[test]
fn test_a_cli_build_frees_its_codegen_state_before_the_late_passes_and_exits_promptly() {
    let main = "<?php\nclass Point { public function __construct(public int $x) {} }\n$p = new Point(4);\necho $p->x * 2, \"\\n\";\n";
    let (stderr, out, _) = compile_cli_files_with_env_and_run(
        &[("main.php", main)],
        "main.php",
        &[("ELEPHC_TEARDOWN_TRACE", "1")],
    );
    assert_eq!(out, "8\n");
    let (late, _) = mark(&stderr, "late passes");
    for released in ["shared state released", "data section released"] {
        let (line, _) = mark(&stderr, released);
        assert!(line < late, "`{released}` came after the late passes:\n{stderr}");
    }
    let (_, written) = mark(&stderr, "output written");
    let (_, returned) = mark(&stderr, "compile returned");
    let (_, joined) = mark(&stderr, "compiler thread joined");
    assert!(returned >= written && joined >= returned, "the marks are out of order:\n{stderr}");
    // A tiny program: what is left between the output and the joined thread is bookkeeping, far
    // below this generous wall bound (debug build, loaded machine).
    assert!(
        joined - written < 250_000,
        "the build took {} us from output written to thread joined:\n{stderr}",
        joined - written
    );
}
