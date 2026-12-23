//! Purpose:
//! Checks bounded loop counters that index array writes, against expected PHP output.
//!
//! Called from:
//! - The focused optimizer codegen integration suite.
//!
//! Key details:
//! - Bounds come from `$argc` so no loop is folded away before EIR.
//! - The representation test reads `--emit-ir`, never a clock.

use super::*;

/// Compiles with heap verification in the selected IR mode, runs, and returns stdout.
fn run(source: &str, optimized: bool) -> String {
    let dir = make_cli_test_dir("elephc_counter_writes");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let mut cmd = elephc_cli_command(&dir);
    cmd.arg("--heap-debug");
    if !optimized {
        cmd.arg("--no-ir-opt");
    }
    let compiled = cmd.arg(&path).output().unwrap();
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary(&path.with_extension(""), &dir);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if std::env::var_os("ELEPHC_PHP_CHECK").is_some() {
        let php = Command::new("php").arg("-n").arg(&path).output().unwrap();
        assert_eq!(output.stdout, php.stdout, "actual PHP oracle");
    }
    String::from_utf8(output.stdout).unwrap()
}

/// Asserts the same PHP output with the IR optimizer on and off.
fn check(source: &str, expected: &str) {
    for optimized in [false, true] {
        assert_eq!(run(source, optimized), expected, "optimized={optimized}");
    }
}

/// Plain, compound, increment and nested writes keep PHP values, and copies stay separate.
#[test]
fn test_counter_array_write_shapes_match_php() {
    let source = r#"<?php
function shapes(int $n): void {
    $a = []; for ($i = 0; $i < $n; $i++) { $a[] = $i; }
    $b = $a;
    for ($j = 0; $j < $n; $j++) { $a[$j] = 7; }
    echo json_encode($a), json_encode($b), "\n";
    for ($j = 0; $j < $n; $j++) { $a[$j] += 2; }
    for ($k = 0; $k < $n; $k++) { $a[$k]++; }
    for ($m = 0; $m < $n; $m++) { $b[$m] = $m; }
    echo json_encode($a), json_encode($b), "\n";
}
function nested(int $n): void {
    $a = []; for ($i = 0; $i < $n; $i++) { $r = []; for ($j = 0; $j < $n; $j++) { $r[] = 0; } $a[] = $r; }
    $c = $a;
    for ($i = 0; $i < $n; $i++) { for ($j = 0; $j < $n; $j++) { $a[$i][$j] = 4; } }
    echo json_encode($a), json_encode($c), "\n";
}
shapes($argc + 2); nested($argc + 1);
"#;
    check(
        source,
        "[7,7,7][0,1,2]\n[10,10,10][0,1,2]\n[[4,4],[4,4]][[0,0],[0,0]]\n",
    );
}

/// Writes that skip slots, go negative, or grow a typed array keep PHP's keys and order.
#[test]
fn test_counter_array_write_gaps_and_growth_match_php() {
    let source = r#"<?php
function stride(int $n): void { $a = ['x', 'y']; for ($j = 0; $j < $n; $j += 3) { $a[$j] = 'z'; } echo json_encode($a), "\n"; }
function empty_start(int $n): void { $a = []; for ($j = 0; $j < $n; $j++) { $a[$j] = 'q'; } echo json_encode($a), "\n"; }
function down(int $n): void { $a = [5]; for ($j = $n; $j > -3; $j--) { $a[$j] = $j; } echo json_encode($a), "\n"; }
function keyed(int $n): void { $a = ['k' => 1]; for ($j = 0; $j < $n; $j++) { $a[$j] = 2; } echo json_encode($a), "\n"; }
function typed_down(int $n): void { $a = [5, 6]; for ($j = $n; $j > -2; $j--) { $a[$j] = $j; } echo json_encode($a), "\n"; }
function compound_gap(int $n): void { $a = [1]; for ($j = 0; $j < $n; $j += 2) { $a[$j] ??= 7; } echo json_encode($a), "\n"; }
function derived(int $n): void { $d = ['s']; for ($j = 0; $j < $n; $j++) { $k = $j + 3; $d[$k] = 'm'; } echo json_encode($d), "\n"; }
stride($argc + 6); empty_start($argc + 2); empty_start($argc - 1); down($argc); keyed($argc + 1);
typed_down($argc + 2); compound_gap($argc + 4); derived($argc + 1);
"#;
    check(
        source,
        concat!(
            "{\"0\":\"z\",\"1\":\"y\",\"3\":\"z\",\"6\":\"z\"}\n",
            "[\"q\",\"q\",\"q\"]\n",
            "[]\n",
            "{\"0\":0,\"1\":1,\"-1\":-1,\"-2\":-2}\n",
            "{\"k\":1,\"0\":2,\"1\":2}\n",
            "{\"0\":0,\"1\":1,\"3\":3,\"2\":2,\"-1\":-1}\n",
            "{\"0\":1,\"2\":7,\"4\":7}\n",
            "{\"0\":\"s\",\"3\":\"m\",\"4\":\"m\"}\n",
        ),
    );
}

/// By-reference arrays, float bounds and counters next to `PHP_INT_MAX` keep PHP semantics.
#[test]
fn test_counter_array_write_references_float_bounds_and_overflow_match_php() {
    let source = r#"<?php
function by_ref(array &$a, int $n): void { for ($j = 0; $j < $n; $j++) { $a[$j] = 3; } }
function float_bound(float $n): void { $a = []; for ($j = 0; $j < $n; $j++) { $a[$j] = 1; } echo json_encode($a), "\n"; }
function near_max(int $n): void {
    $a = []; $c = 0;
    for ($j = PHP_INT_MAX - 1; $c < $n; $j++) { $a[$j] = 1; $c++; }
    echo gettype($j), ':', count($a), "\n";
}
$r = [1]; $s = $r; by_ref($r, $argc + 1); echo json_encode($r), json_encode($s), "\n";
float_bound($argc + 1.5);
near_max($argc + 1);
"#;
    check(source, "[3,3][1]\n[1,1,1]\ndouble:2\n");
}

/// Returns the EIR of the function `name`, failing when the program does not compile.
fn function_ir(source: &str, name: &str) -> String {
    let dir = make_cli_test_dir("elephc_counter_writes_ir");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let output = elephc_cli_command(&dir).arg("--emit-ir").arg(&path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout)
        .unwrap()
        .split(&format!("function {name}("))
        .nth(1)
        .unwrap()
        .split("\n  function ")
        .next()
        .unwrap()
        .to_string()
}

/// A counter indexing a write is a raw integer: no boxed increment, comparison or key box.
#[test]
fn test_counter_array_write_counter_stays_unboxed() {
    let source = r#"<?php
function run(int $n): int {
    $a = [];
    for ($i = 0; $i < $n; $i++) { $a[] = $i; }
    for ($j = 0; $j < $n; $j++) { $a[$j] = 7; }
    for ($j = 0; $j < $n; $j++) { $a[$j] += 2; }
    for ($k = 0; $k < $n; $k++) { $a[$k]++; }
    return $a[0];
}
echo run($argc + 3);
"#;
    let body = function_ir(source, "run");
    for boxed in ["php_rel_cmp", "mixed_box"] {
        assert!(!body.contains(boxed), "{boxed} came back:\n{body}");
    }
    // The one boxed increment left is the element's own `$a[$k]++`, never a counter's.
    assert_eq!(body.matches("str_inc_dec").count(), 1, "{body}");
    assert!(body.contains("ichecked_add_to_int") || body.contains("iadd"), "{body}");
}

/// A nullable element beside a counter adds, subtracts and multiplies as PHP's null-as-zero,
/// still promoting to float on overflow.
#[test]
fn test_counter_array_write_nullable_element_arithmetic_matches_php() {
    let source = r#"<?php
function nul(int $n): void { $a = [null, 5, PHP_INT_MAX]; for ($j = 0; $j < $n; $j++) { var_dump($a[$j] + $j, $a[$j] - $j, $a[$j] * $j, $j - $a[$j]); } }
nul($argc + 2);
"#;
    check(
        source,
        concat!(
            "int(0)\nint(0)\nint(0)\nint(0)\n",
            "int(6)\nint(4)\nint(5)\nint(-4)\n",
            "float(9.223372036854776E+18)\nint(9223372036854775805)\n",
            "float(1.8446744073709552E+19)\nint(-9223372036854775805)\n",
        ),
    );
}

/// A write loop and a read loop sharing one counter name leave that counter unboxed even when
/// the written value does checked arithmetic on it.
#[test]
fn test_counter_array_write_shared_counter_stays_unboxed() {
    let source = r#"<?php
function run(int $n, int $rounds): int {
    $a = [];
    for ($i = 0; $i < $n; $i++) { $a[] = 1; }
    $sum = 0;
    for ($r = 0; $r < $rounds; $r++) {
        for ($i = 0; $i < $n; $i++) { $a[$i] = ($a[$i] + $i + $r) % 100003; }
        for ($i = 0; $i < $n; $i++) { $sum += $a[$i]; }
    }
    return $sum;
}
echo run($argc + 9, $argc + 2), "\n";
"#;
    check(source, "340\n");
    let body = function_ir(source, "run");
    for boxed in ["= ichecked_add ", "str_inc_dec"] {
        assert!(!body.contains(boxed), "boxed counter step ({boxed}):\n{body}");
    }
}
