//! Purpose:
//! End-to-end regressions for two compile-time refusals of valid PHP: a local reassigned to a
//! union that keeps its old type, and a nullable value returned from a non-nullable declaration.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core` through Rust's test harness.
//!
//! Key details:
//! - Fixtures depend on `$argc` so AST folding cannot remove the construct under test.
//! - Diagnostic lines are asserted through the raw capture, which keeps PHP's display copy.

use crate::support::*;

/// The canonical `strpos` scan loop widens `$pos` from `int` to `int|false`, at top level, in a
/// function body and on a parameter.
#[test]
fn strpos_scan_loop_widens_the_offset_local() {
    let out = compile_and_run(
        r#"<?php
$t = "banana" . $argc; $pos = 0; $n = 0;
while (($pos = strpos($t, "a", $pos)) !== false) { $pos++; $n++; }
echo $n, "\n"; var_dump($pos);
function local(string $t): int {
    $pos = 0; $n = 0;
    while (($pos = strpos($t, "a", $pos)) !== false) { $pos++; $n++; }
    var_dump($pos);
    return $n;
}
function param(string $t, int $pos): int {
    $n = 0;
    while (($pos = strpos($t, "a", $pos)) !== false) { $pos++; $n++; }
    var_dump($pos);
    return $n;
}
echo local("banana" . $argc), "\n";
echo param("banana" . $argc, $argc - 1), "\n";
"#,
    );
    assert_eq!(out, "3\nbool(false)\nbool(false)\n3\nbool(false)\n3\n");
}

/// A local widens to `int|string`, `?int` and scalar unions across loops and branch merges.
#[test]
fn locals_widen_to_scalar_unions() {
    let out = compile_and_run(
        r#"<?php
function maybe(int $i): ?int { return $i > 1 ? null : $i; }
function either(int $i): int|string { return $i > 1 ? "s" : $i; }
$x = 0; if ($argc > 0) { $x = maybe($argc); } var_dump($x);
$y = 0; for ($i = 0; $i < 3; $i++) { $y = either($i * $argc); var_dump($y); }
$z = 0; $i = 0; while ($i < 3) { $z = maybe($i * $argc); $i++; var_dump($z); }
function f(int $p, int $k) {
    if ($k > 0) { $p = maybe($k + 1); }
    var_dump($p);
    $p = 3;
    $p = either($k);
    var_dump($p);
}
f(1, $argc);
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(0)\nint(1)\nstring(1) \"s\"\nint(0)\nint(1)\nNULL\nNULL\nint(1)\n"
    );
}

/// `++` on a widened `int|false` local follows PHP for both arms: `false` stays `false` and
/// warns, and an integer increments.
#[test]
fn increment_of_a_scalar_union_follows_the_runtime_value() {
    let out = compile_and_run_capture_raw(
        r#"<?php
function step(int $k) {
    $x = strpos("abc$k", "z"); $x++; var_dump($x);
    $y = strpos("abc$k", "c"); ++$y; var_dump($y);
    $z = $k > 0 ? null : "a"; $z--; var_dump($z);
    $w = strpos("abc$k", "z"); $w--; var_dump($w);
}
step($argc);
"#,
    );
    assert!(out.success, "stderr: {}", out.stderr);
    for expected in [
        "Increment on type bool has no effect",
        "Decrement on type null has no effect",
        "Decrement on type bool has no effect",
    ] {
        assert!(out.stdout.contains(expected), "missing {expected:?}: {}", out.stdout);
    }
    let values: Vec<&str> = out
        .stdout
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("Warning:"))
        .collect();
    assert_eq!(values, ["bool(false)", "int(3)", "NULL", "bool(false)"]);
}

/// A boxed `mixed` bool is left unchanged by `++`/`--`, with the warning on the right line.
#[test]
fn increment_of_a_boxed_bool_warns_and_keeps_it() {
    let out = compile_and_run_capture_raw(
        "<?php\nfunction m(mixed $v) { $v++; var_dump($v); $v--; var_dump($v); }\nm($argc > 0);\n",
    );
    assert!(out.success, "stderr: {}", out.stderr);
    assert!(out.stdout.contains("Increment on type bool has no effect"), "{}", out.stdout);
    assert!(out.stdout.contains("Decrement on type bool has no effect"), "{}", out.stdout);
    assert_eq!(out.stdout.matches("on line 2").count(), 2, "{}", out.stdout);
    assert_eq!(out.stdout.matches("bool(true)").count(), 2, "{}", out.stdout);
}

/// An array element that may be missing flows into a declared `int` return: present values
/// return, and a missing key warns and throws PHP's `TypeError`, from functions, methods and
/// closures.
#[test]
fn nullable_element_return_is_checked_at_run_time() {
    let out = compile_and_run_capture_raw(
        r#"<?php
class A { public function m(int $k): int { $a = [1]; for ($j = 0; $j < $k; $j++) { $a[$j] = 7; } return $a[5]; } }
function run(int $n): int { $a = [1,2,3]; for ($j = 0; $j < 3; $j++) { $a[$j] = 7; } return $a[$n]; }
echo run($argc), "\n";
try { echo run($argc + 9), "\n"; } catch (TypeError $e) { echo $e->getMessage(), " @", $e->getLine(), "\n"; }
try { echo (new A)->m($argc), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$c = function (int $n): int { $a = [1,2,3]; for ($j = 0; $j < 3; $j++) { $a[$j] = 7; } return $a[$n]; };
echo $c($argc), "\n";
"#,
    );
    assert!(out.success, "stderr: {}", out.stderr);
    assert!(out.stdout.starts_with("7\n"), "{}", out.stdout);
    assert!(out.stdout.contains("Warning: Undefined array key 10"), "{}", out.stdout);
    assert!(out.stdout.contains("run(): Return value must be of type int, null returned @3\n"),
        "{}", out.stdout);
    assert!(out.stdout.contains("A::m(): Return value must be of type int, null returned\n"),
        "{}", out.stdout);
    assert!(out.stdout.ends_with("7\n"), "{}", out.stdout);
}

/// An uncaught refused return ends the process with PHP's exit status and fatal message.
#[test]
fn uncaught_nullable_return_is_fatal() {
    let out = compile_and_run_capture_raw(
        r#"<?php
function run(int $n): int { $a = [1,2,3]; for ($j = 0; $j < 3; $j++) { $a[$j] = 7; } return $a[$n]; }
echo run($argc + 8), "\n";
"#,
    );
    assert!(!out.success);
    assert_eq!(out.status.code(), Some(255));
    let shown = format!("{}{}", out.stdout, out.stderr);
    assert!(shown.contains("Undefined array key 9"), "{shown}");
    assert!(
        shown.contains("Uncaught TypeError: run(): Return value must be of type int, null returned"),
        "{shown}"
    );
}

/// Nullable values returned from every kind of scalar declaration are accepted when they
/// hold a value and refused with PHP's message when they are `null`, including inside `try`.
#[test]
fn nullable_returns_of_every_declared_type() {
    let out = compile_and_run(
        r#"<?php
function a(?int $x): int { return $x; }
function s(?string $x): string { return $x; }
function f(?int $x): float { return $x; }
function b(?int $x): bool { return $x; }
function u(?int $x): int|string { return $x; }
foreach (['a', 's', 'f', 'b', 'u'] as $fn) {
    $v = match ($fn) { 's' => "7", default => 7 };
    var_dump($fn($argc > 0 ? $v : null));
    try { var_dump($fn($argc > 9 ? $v : null)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function inner(?int $x): int { try { return $x; } catch (TypeError $e) { return -2; } }
var_dump(inner($argc > 9 ? 1 : null));
function fin(?int $x): int { try { return $x; } finally { echo "fin\n"; } }
try { fin($argc > 9 ? 1 : null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
function gen(?int $x): Generator { yield 1; return $x; }
$g = gen($argc > 9 ? 1 : null); foreach ($g as $v) { echo $v, "\n"; } var_dump($g->getReturn());
"#,
    );
    let refused = |name: &str, ty: &str| format!("{name}(): Return value must be of type {ty}, null returned\n");
    let expected = [
        "int(7)\n".to_string(), refused("a", "int"),
        "string(1) \"7\"\n".to_string(), refused("s", "string"),
        "float(7)\n".to_string(), refused("f", "float"),
        "bool(true)\n".to_string(), refused("b", "bool"),
        "int(7)\n".to_string(), refused("u", "string|int"),
        "int(-2)\nfin\n".to_string(), refused("fin", "int"),
        "1\nNULL\n".to_string(),
    ]
    .concat();
    assert_eq!(out, expected);
}
