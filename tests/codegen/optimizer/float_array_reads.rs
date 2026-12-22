//! Purpose:
//! Checks that `float` array element reads consumed by float arithmetic allocate nothing, and
//! that every read keeps PHP's missing-key, `null`, special-value and write semantics.
//!
//! Called from:
//! - The focused optimizer codegen integration suite.
//!
//! Key details:
//! - Sizes come from `$argc` so no loop or read is folded away before EIR.
//! - Expected outputs were produced by PHP; `FILE` stands for the fixture path in warnings.
//! - The allocation test reads `--gc-stats`, never a clock.

use super::*;

/// Compiles with heap verification in the selected IR mode, runs, and returns stdout with the
/// fixture path replaced by `FILE`, plus the number of heap allocations.
fn run(source: &str, optimized: bool) -> (String, usize) {
    let dir = make_cli_test_dir("elephc_float_reads");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let mut cmd = elephc_cli_command(&dir);
    cmd.args(["--heap-debug", "--gc-stats"]);
    if !optimized {
        cmd.arg("--no-ir-opt");
    }
    let compiled = cmd.arg(&path).output().unwrap();
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary(&path.with_extension(""), &dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("HEAP DEBUG: leak summary: clean"), "{stderr}");
    if std::env::var_os("ELEPHC_PHP_CHECK").is_some() {
        let php = Command::new("php").arg("-n").arg(&path).output().unwrap();
        assert_eq!(output.stdout, php.stdout, "actual PHP oracle");
    }
    let allocs = stderr
        .lines()
        .find_map(|line| line.strip_prefix("GC: allocs="))
        .and_then(|line| line.split_once(' '))
        .and_then(|(allocs, _)| allocs.parse().ok())
        .expect("GC allocation counter");
    let file = fs::canonicalize(&path).unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout)
        .replace(&file.display().to_string(), "FILE")
        .replace(&path.display().to_string(), "FILE");
    (stdout, allocs)
}

/// Asserts PHP's output with the IR optimizer on and off.
fn check(source: &str, expected: &str) {
    for optimized in [false, true] {
        assert_eq!(run(source, optimized).0, expected, "optimized={optimized}");
    }
}

/// Missing and negative keys warn and read as `null`, including in raw float arithmetic.
#[test]
fn test_float_element_read_misses_match_php() {
    check(
        r#"<?php
function misses(int $n): void {
    $a = []; $b = [];
    for ($i = 0; $i < $n; $i++) { $a[] = $i * 0.5; $b[] = 1.0 / ($i + 1); }
    echo $a[$n] * 2.0, " ", 1.0 + $a[-1], " ", $a[$n] - 0.0, " ", (float) $a[$n], "\n";
    var_dump($a[$n] * $b[$n], $a[$n] - $b[$n], $a[$n] === null, $a[$n] < -1.0);
    var_dump($a[$n] ?? 3.5, isset($a[$n]), $a[$n]);
    $z = -0.0;
    var_dump($z + $a[$n], $z - $a[$n], $z + $a[$n] * $b[$n], $z + ($a[$n] * $b[$n] - $a[$n]));
    var_dump($a[$n] * -5.0, $a[$n] * $n, $z + $a[$n] * $n);
}
function divide(int $n): void {
    $a = []; for ($i = 0; $i < $n; $i++) { $a[] = $i * 0.5; }
    try { echo 1.0 / $a[$n + 9], "\n"; } catch (DivisionByZeroError $e) { echo $e->getMessage(), "\n"; }
}
divide($argc + 3);
misses($argc + 3);
"#,
        "\nWarning: Undefined array key 13 in FILE on line 14\nDivision by zero\n\nWarning: Undefined array key 4 in FILE on line 5\n0 \nWarning: Undefined array key -1 in FILE on line 5\n1 \nWarning: Undefined array key 4 in FILE on line 5\n0 \nWarning: Undefined array key 4 in FILE on line 5\n0\n\nWarning: Undefined array key 4 in FILE on line 6\n\nWarning: Undefined array key 4 in FILE on line 6\n\nWarning: Undefined array key 4 in FILE on line 6\n\nWarning: Undefined array key 4 in FILE on line 6\n\nWarning: Undefined array key 4 in FILE on line 6\n\nWarning: Undefined array key 4 in FILE on line 6\nint(0)\nint(0)\nbool(true)\nbool(true)\n\nWarning: Undefined array key 4 in FILE on line 7\nfloat(3.5)\nbool(false)\nNULL\n\nWarning: Undefined array key 4 in FILE on line 9\n\nWarning: Undefined array key 4 in FILE on line 9\n\nWarning: Undefined array key 4 in FILE on line 9\n\nWarning: Undefined array key 4 in FILE on line 9\n\nWarning: Undefined array key 4 in FILE on line 9\n\nWarning: Undefined array key 4 in FILE on line 9\n\nWarning: Undefined array key 4 in FILE on line 9\nfloat(0)\nfloat(-0)\nfloat(0)\nfloat(0)\n\nWarning: Undefined array key 4 in FILE on line 10\n\nWarning: Undefined array key 4 in FILE on line 10\n\nWarning: Undefined array key 4 in FILE on line 10\nfloat(-0)\nint(0)\nfloat(0)\n",
    );
}

/// A float array that may skip a slot is hash storage at run time: its copies, whole-value
/// reads and missing keys must still follow PHP.
#[test]
fn test_skipping_float_array_copies_and_misses_match_php() {
    let source = r#"<?php
function run(int $n): void {
    $y = [1.5];
    for ($i = 3; $i < $n + 3; $i += 2) { $y[$i] = 2.5; }
    echo json_encode($y), "\n";
    $c = $y;
    echo json_encode($c), "\n";
    $c[] = 1.0;
    echo json_encode($c), "\n", $y[$n + 9] * 1.0, "\n";
}
run($argc + 3);
"#;
    let out = compile_and_run_capture(source);
    assert!(out.success, "{}", out.stderr);
    assert!(out.stdout.contains(r#"{"0":1.5,"3":2.5,"5":2.5}
{"0":1.5,"3":2.5,"5":2.5}
{"0":1.5,"3":2.5,"5":2.5,"6":1}
"#), "{}", out.stdout);
    assert!(format!("{}{}", out.stdout, out.stderr).contains("Undefined array key 13"), "{}{}", out.stdout, out.stderr);
}
