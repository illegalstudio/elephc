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

/// NAN, INF, -0.0, reads after loop writes, copies, matrices and `array` parameters match PHP.
#[test]
fn test_float_element_values_and_writes_match_php() {
    check(
        r#"<?php
function sum(array $row): float { $t = 0.0; for ($i = 0; $i < count($row); $i++) { $t += $row[$i]; } return $t; }
function specials(int $n): void {
    $v = [NAN, INF, -INF, -0.0, 0.0, 1.5];
    for ($i = 0; $i < $n + 5; $i++) { var_dump($v[$i] * 1.0, $v[$i] + 0.0, $v[$i] * -1.0, $v[$i]); }
}
function writes(int $n): void {
    $a = []; $b = [];
    for ($i = 0; $i < $n; $i++) { $a[] = $i * 0.5; $b[] = 1.0 / ($i + 1); }
    $c = $a; $s = 0.0;
    for ($r = 0; $r < 3; $r++) {
        for ($i = 0; $i < $n; $i++) { $a[$i] = $a[$i] * 0.999 + $b[$i]; $s += $a[$i]; }
        for ($i = 0; $i < $n; $i++) { $s += $a[$i] * $b[$i]; }
    }
    var_dump($s, $a, $c);
    echo sum($a), "\n";
}
function matrix(int $n): void {
    $m = [];
    for ($i = 0; $i < $n; $i++) { $row = []; for ($j = 0; $j < $n; $j++) { $row[] = ($i + $j) * 0.25; } $m[] = $row; }
    $t = 0.0;
    for ($i = 0; $i < $n; $i++) { for ($j = 0; $j <= $n; $j++) { $t += $m[$i][$j]; $t = $t + $m[$i][$j] * 2.0; } }
    var_dump($t, $m[0][$n] * 1.0, $m[$n][0] * 1.0);
}
function quotients(int $n): void {
    $q = []; for ($i = 0; $i < $n; $i++) { $q[] = 1.0 / ($i + 1); $q[] = ($i * 2) + 0.5; $q[] = ($i - 1) * 1.5; $q[] = 10.0 - ($i + 3); }
    var_dump($q);
}
function nullable(?float $p, int $n): void {
    $a = [1.5, 2.5]; $a[$n] = 1.0 + $p; $x = 2.0 + $p; var_dump($a, $x);
}
specials($argc);
writes($argc + 3);
matrix($argc + 2);
quotients($argc + 1);
nullable($argc > 1 ? 1.0 : null, $argc - 1);
"#,
        "float(NAN)\nfloat(NAN)\nfloat(NAN)\nfloat(NAN)\nfloat(INF)\nfloat(INF)\nfloat(-INF)\nfloat(INF)\nfloat(-INF)\nfloat(-INF)\nfloat(INF)\nfloat(-INF)\nfloat(-0)\nfloat(0)\nfloat(0)\nfloat(-0)\nfloat(0)\nfloat(0)\nfloat(-0)\nfloat(0)\nfloat(1.5)\nfloat(1.5)\nfloat(-1.5)\nfloat(1.5)\nfloat(32.878908225208335)\narray(4) {\n  [0]=>\n  float(2.997001)\n  [1]=>\n  float(1.9970019995)\n  [2]=>\n  float(1.9960033323333333)\n  [3]=>\n  float(2.2447547485)\n}\narray(4) {\n  [0]=>\n  float(0)\n  [1]=>\n  float(0.5)\n  [2]=>\n  float(1)\n  [3]=>\n  float(1.5)\n}\n9.2347610803333\n\nWarning: Undefined array key 3 in FILE on line 22\n\nWarning: Undefined array key 3 in FILE on line 22\n\nWarning: Undefined array key 3 in FILE on line 22\n\nWarning: Undefined array key 3 in FILE on line 22\n\nWarning: Undefined array key 3 in FILE on line 22\n\nWarning: Undefined array key 3 in FILE on line 22\n\nWarning: Undefined array key 3 in FILE on line 23\n\nWarning: Undefined array key 3 in FILE on line 23\n\nWarning: Trying to access array offset on null in FILE on line 23\nfloat(13.5)\nfloat(0)\nfloat(0)\narray(8) {\n  [0]=>\n  float(1)\n  [1]=>\n  float(0.5)\n  [2]=>\n  float(-1.5)\n  [3]=>\n  float(7)\n  [4]=>\n  float(0.5)\n  [5]=>\n  float(2.5)\n  [6]=>\n  float(0)\n  [7]=>\n  float(6)\n}\narray(2) {\n  [0]=>\n  float(1)\n  [1]=>\n  float(2.5)\n}\nfloat(2)\n",
    );
}

/// Float reads in the accumulate and update loops of a numeric kernel allocate no box.
#[test]
fn test_float_element_reads_in_arithmetic_do_not_allocate() {
    let source = r#"<?php
function run(int $n, int $rounds): void {
    $a = []; $b = [];
    for ($i = 0; $i < $n; $i++) { $a[] = $i * 0.5; $b[] = 1.0 / ($i + 1); }
    $s = 0.0;
    for ($r = 0; $r < $rounds; $r++) {
        for ($i = 0; $i < $n; $i++) { $a[$i] = $a[$i] * 0.999 + $b[$i]; }
        for ($i = 0; $i < $n; $i++) { $s += $a[$i] * $b[$i]; }
    }
    echo (int) ($s * 1000), "\n";
}
run($argc * 500, $argc * 20);
"#;
    let (stdout, allocs) = run(source, true);
    assert_eq!(stdout, "5223452\n");
    // 20000 element reads: boxing any of them would exceed this by orders of magnitude.
    assert!(allocs < 100, "element reads allocate again: {allocs}");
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

/// A hash-returning contract meets boxed indexed storage after several keyed writes.
#[test]
fn test_keyed_writes_then_return_of_a_float_array_match_php() {
    check(
        r#"<?php
function f(int $n) {
    $a = [];
    for ($i = 0; $i < $n; $i++) { $a[] = 1.0 / ($i + 1); }
    $a[$n + 2] += 1.5; $a[0] *= 3.0; $a[1]++;
    return $a;
}
function g(array $a) { return $a[0] + $a[1] * 2.0; }
function lit(int $n) { $a = [1.5]; $a[$n] = 1.0; $a[1] = 3; return $a; }
$r = f($argc + 4); var_dump(g($r), array_sum($r), $r, lit($argc));
"#,
        "\nWarning: Undefined array key 7 in FILE on line 5\nfloat(6)\nfloat(6.783333333333333)\narray(6) {\n  [0]=>\n  float(3)\n  [1]=>\n  float(1.5)\n  [2]=>\n  float(0.3333333333333333)\n  [3]=>\n  float(0.25)\n  [4]=>\n  float(0.2)\n  [7]=>\n  float(1.5)\n}\narray(2) {\n  [0]=>\n  float(1.5)\n  [1]=>\n  int(3)\n}\n",
    );
}

/// A miss on a boxed element read names the line of the read, not of the previous statement.
#[test]
fn test_boxed_element_miss_warning_names_its_own_line() {
    check(
        r#"<?php
function f(int $n) {
    $a = [1.5, "s"];
    var_dump($n);
    var_dump($a[$n], $a[$n] + 1.5);
}
f($argc + 4);
"#,
        "int(5)\n\nWarning: Undefined array key 5 in FILE on line 5\n\nWarning: Undefined array key 5 in FILE on line 5\nNULL\nfloat(1.5)\n",
    );
}

/// A missing key of a float-valued hash reads as `null`, and as `0.0` only in float arithmetic.
#[test]
fn test_float_hash_read_misses_match_php() {
    check(
        r#"<?php
function f(int $n): void {
    $h = ["x" => 1.5];
    var_dump($h["y" . $n], $h["x"], $h["y" . $n] === null, $h["y" . $n] ?? 2.5);
    var_dump($h["y" . $n] * 2.0, $h["x"] + 1.0, (float) $h["y" . $n]);
    $v = $h["y" . $n]; var_dump($v);
    $h["x"] += 0.5; var_dump($h);
}
f($argc);
"#,
        "\nWarning: Undefined array key \"y1\" in FILE on line 4\n\nWarning: Undefined array key \"y1\" in FILE on line 4\nNULL\nfloat(1.5)\nbool(true)\nfloat(2.5)\n\nWarning: Undefined array key \"y1\" in FILE on line 5\n\nWarning: Undefined array key \"y1\" in FILE on line 5\nfloat(0)\nfloat(2.5)\nfloat(0)\n\nWarning: Undefined array key \"y1\" in FILE on line 6\nNULL\narray(1) {\n  [\"x\"]=>\n  float(2)\n}\n",
    );
}
