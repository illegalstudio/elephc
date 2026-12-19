//! Purpose:
//! End-to-end coverage for the `memory_limit` accounting of the indexed-array merge sort's
//! scratch buffers (`sort`, `rsort`, `usort`): the scratch is charged before it is allocated,
//! visible to `memory_get_usage()` while live, refused with php's fatal when it does not fit,
//! and released on every exit path.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The scratch of the integer merge sort is two copies of the payload (`2 * 8 * count` bytes).
//!   `range()` yields an exactly sized integer array (8 bytes a slot), so 50,000 slots hold 0.4 MB
//!   and need 0.8 MB of scratch (they fit under the 2M these fixtures compile with), while
//!   100,000 slots hold 0.8 MB and need 1.6 MB (they do not). `ini_set()` cannot pin a tighter
//!   limit because it refuses one below the arena already reserved.
//! - Arrays built with `$a[] = ...` are `mixed`-typed and sort through `__rt_sort_mixed`, whose
//!   ordinal sidecar (`8 * count` bytes) is charged the same way; an array of 60,000 of them
//!   holds about 2.9 MB live, so its 480,000-byte sidecar crosses a 3M limit.
//! - Fixtures compile through the CLI because `--ini memory_limit=...` is a CLI flag, and they
//!   read the raw stdout because the fatal report is php's display copy.

use crate::support::*;

/// Compiles `source` with the given `memory_limit` and returns the raw process output.
fn run_with_limit(prefix: &str, limit: &str, source: &str) -> std::process::Output {
    let dir = make_cli_test_dir(prefix);
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();
    let compile = elephc_cli_command(&dir)
        .args(["--ini", &format!("memory_limit={limit}")])
        .arg(&php_path)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    fs::remove_dir_all(&dir).unwrap();
    run
}

/// An integer sort whose scratch (800,000 bytes for 50,000 slots) fits under the limit succeeds,
/// sorts correctly, and leaves the usage exactly where it started: the charge is released on
/// the normal exit, for `sort`, `rsort` and `usort` alike.
#[test]
fn test_memory_limit_sort_within_limit_succeeds_and_releases_the_scratch() {
    let run = run_with_limit(
        "elephc_sortmem_ok",
        "2M",
        r#"<?php
$a = range(50000, 1);
$cmp = fn($x, $y) => $x <=> $y;
$before = memory_get_usage();
sort($a);
echo $a[0], ",", $a[49999], "|", memory_get_usage() === $before ? "released" : "leaked", "|";
rsort($a);
echo $a[0], ",", $a[49999], "|", memory_get_usage() === $before ? "released" : "leaked", "|";
usort($a, $cmp);
echo $a[0], ",", $a[49999], "|", memory_get_usage() === $before ? "released" : "leaked";
"#,
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{stdout}");
    assert_eq!(stdout, "1,50000|released|50000,1|released|1,50000|released");
}

/// An integer sort whose scratch does not fit under the limit dies with php's "Allowed memory
/// size" fatal, naming the configured limit and the scratch (1,600,000 bytes for 100,000
/// slots) as the tried size, with exit status 255.
#[test]
fn test_memory_limit_sort_scratch_over_the_limit_is_a_php_fatal() {
    let run = run_with_limit(
        "elephc_sortmem_fatal",
        "2M",
        r#"<?php
$a = range(100000, 1);
echo "built\n";
sort($a);
echo "sorted\n";
"#,
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(255), "{stdout}");
    assert!(
        stdout.starts_with("built\n\nFatal error: Allowed memory size of 2097152 bytes exhausted (tried to allocate 1600000 bytes) in "),
        "{stdout}"
    );
    assert!(stdout.contains("/main.php on line 4\nStack trace:\n"), "{stdout}");
    assert!(!stdout.contains("sorted"), "{stdout}");
}

/// A `mixed`-typed array (built by appending) sorts through the ordinal-sidecar path: the
/// sidecar (480,000 bytes for 60,000 slots) is charged too, so the sort dies with the same
/// fatal under a limit the array alone fits, and a smaller array releases it again.
#[test]
fn test_memory_limit_sort_mixed_sidecar_is_charged() {
    let fatal = run_with_limit(
        "elephc_sortmem_mixed_fatal",
        "3M",
        r#"<?php
$a = [];
for ($i = 0; $i < 60000; $i++) { $a[] = 60000 - $i; }
echo "built\n";
sort($a);
echo "sorted\n";
"#,
    );
    let stdout = String::from_utf8_lossy(&fatal.stdout);
    assert_eq!(fatal.status.code(), Some(255), "{stdout}");
    assert!(
        stdout.starts_with("built\n\nFatal error: Allowed memory size of 3145728 bytes exhausted (tried to allocate 480000 bytes) in "),
        "{stdout}"
    );
    let ok = run_with_limit(
        "elephc_sortmem_mixed_ok",
        "3M",
        r#"<?php
$a = [];
for ($i = 0; $i < 40000; $i++) { $a[] = 40000 - $i; }
$before = memory_get_usage();
sort($a);
echo $a[0], ",", $a[39999], "|", memory_get_usage() === $before ? "released" : "leaked";
"#,
    );
    let stdout = String::from_utf8_lossy(&ok.stdout);
    assert_eq!(ok.status.code(), Some(0), "{stdout}");
    assert_eq!(stdout, "1,40000|released");
}

/// Inside a `usort` comparator `memory_get_usage()` includes the live scratch buffers (16,000
/// bytes for 1,000 slots), and it falls back to the starting value once the sort returns.
#[test]
fn test_memory_limit_sort_scratch_is_visible_inside_a_comparator() {
    let run = run_with_limit(
        "elephc_sortmem_visible",
        "16M",
        r#"<?php
$a = range(1000, 1);
$peak = 0;
$cmp = function ($x, $y) use (&$peak) {
    $peak = max($peak, memory_get_usage());
    return $x <=> $y;
};
$before = memory_get_usage();
usort($a, $cmp);
echo $peak - $before >= 16000 ? "counted" : "missing", "|";
echo memory_get_usage() === $before ? "released" : "leaked";
"#,
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{stdout}");
    assert_eq!(stdout, "counted|released", "{stdout}");
}

/// A comparator that throws frees the scratch and releases its charge before the exception
/// propagates: three throwing sorts leave room for a final sort under a limit that only fits
/// one scratch at a time (a leaked 800 kB scratch per round would exhaust it).
#[test]
fn test_memory_limit_sort_comparator_throw_releases_the_scratch() {
    let run = run_with_limit(
        "elephc_sortmem_throw",
        "2M",
        r#"<?php
$a = range(50000, 1);
$bad = function ($x, $y) { throw new RuntimeException("boom"); };
for ($round = 0; $round < 3; $round++) {
    try {
        usort($a, $bad);
    } catch (RuntimeException $e) {
        echo $e->getMessage(), "|";
    }
    unset($e);
    if ($round === 0) { $base = memory_get_usage(); }
    echo memory_get_usage() === $base ? "stable|" : "leaked|";
}
echo $a[0], "|";
sort($a);
echo $a[0], ",", $a[49999];
"#,
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{stdout}");
    assert_eq!(stdout, "boom|stable|boom|stable|boom|stable|50000|1,50000");
}

/// `uasort` / `uksort` stage their order buffer (`8 * (count + 1)` bytes) outside the heap too:
/// it is visible inside the comparator, released after the sort, and released when the
/// comparator throws.
#[test]
fn test_memory_limit_user_hash_sort_order_buffer_is_charged_and_released() {
    let run = run_with_limit(
        "elephc_sortmem_hash",
        "16M",
        r#"<?php
$h = ["seed" => 0];
for ($i = 0; $i < 1000; $i++) { $h["k" . $i] = 1000 - $i; }
$peak = 0;
$cmp = function ($x, $y) use (&$peak) {
    $peak = max($peak, memory_get_usage());
    return $x <=> $y;
};
$bad = function ($x, $y) { throw new RuntimeException("boom"); };
uasort($h, $cmp);
$before = memory_get_usage();
$peak = 0;
uasort($h, $cmp);
echo $peak - $before >= 8008 ? "counted" : "missing", "|";
echo memory_get_usage() === $before ? "released" : "leaked", "|";
try { uasort($h, $bad); } catch (RuntimeException $e) { echo $e->getMessage(), "|"; }
unset($e);
echo memory_get_usage() === $before ? "released" : "leaked", "|";
$peak = 0;
uksort($h, function ($x, $y) use (&$peak) { $peak = max($peak, memory_get_usage()); return strcmp($x, $y); });
echo $peak - $before >= 8008 ? "counted" : "missing";
"#,
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{stdout}");
    assert_eq!(stdout, "counted|released|boom|released|counted");
}

/// A comparator that calls `exit()` ends the process cleanly with its status, with no fatal
/// from the accounting.
#[test]
fn test_memory_limit_sort_comparator_exit_ends_the_process() {
    let run = run_with_limit(
        "elephc_sortmem_exit",
        "4M",
        r#"<?php
$a = [3, 1, 2];
usort($a, function ($x, $y) { echo "exit\n"; exit(7); });
echo "unreachable";
"#,
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(7), "{stdout}");
    assert_eq!(stdout, "exit\n");
}
