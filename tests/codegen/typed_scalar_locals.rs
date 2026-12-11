//! Purpose:
//! End-to-end coverage for stores into locals declared `int`, `float`, `string` or `bool`,
//! which bind like a parameter of the declared type.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `codegen_tests_runtime.rs`.
//!
//! Key details:
//! - Every fixture runs in both EIR modes with `--heap-debug`, and again through `eval()`,
//!   which must print the same thing.
//! - The `mixed` matrix is PHP's own: `function ti(int $t)` called with the same values prints
//!   the same lines (only the `TypeError` text differs, `Typed local $t expects int` here).
//! - Values come from a runtime-indexed array or `$argc`, so folding cannot decide them.
//! - A warning or deprecation is compared without its location, which names the compiled file
//!   or `eval()`.

use crate::support::*;
use std::fs;

/// Compiles `source` in one EIR mode, runs it with heap debugging, and returns its stdout.
fn run(source: &str, optimized: bool) -> String {
    let dir = make_cli_test_dir("elephc_typed_scalar_locals");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let mut command = elephc_cli_command(&dir);
    command.arg("--heap-debug");
    if !optimized { command.arg("--no-ir-opt"); }
    let compile = command.arg(&path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let output = run_binary(&path.with_extension(""), &dir);
    fs::remove_dir_all(&dir).unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stderr.contains("HEAP DEBUG: leak summary: clean"), "{stderr}");
    stdout
}

/// Drops blank lines and a diagnostic's ` in FILE on line N` suffix, which differ between a
/// compiled file and `eval()`'d code.
fn normalize(output: &str) -> String {
    output
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            if !(line.starts_with("Warning: ") || line.starts_with("Deprecated: ")) {
                return line;
            }
            let Some(on_line) = line.rfind(" on line ") else { return line };
            match line[..on_line].rfind(" in ") {
                Some(at) => &line[..at],
                None => line,
            }
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Asserts `source` prints `expected` compiled in both EIR modes and run through `eval()`.
fn assert_everywhere(source: &str, expected: &str) {
    for optimized in [false, true] {
        assert_eq!(normalize(&run(source, optimized)), expected, "optimized: {optimized}");
    }
    let body = source.trim_start_matches("<?php").replace('\\', "\\\\").replace('\'', "\\'");
    let evaluated = run(&format!("<?php eval('{body}');"), true);
    assert_eq!(normalize(&evaluated), expected, "eval()");
}

/// A `mixed` value stored into a declared scalar converts or throws exactly as PHP binds it to
/// a parameter of that type. It used to be read as the declared scalar straight from the box.
#[test]
fn test_typed_scalar_locals_bind_mixed_like_parameters() {
    let source = r#"<?php
function m(int $i): mixed { return [42, '42', '42abc', 'abc', null, 2.0, true, '1e3'][$i]; }
for ($i = 0; $i < 8; $i++) {
    try { int $t = m($i); var_dump($t); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { float $f = m($i); var_dump($f); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { string $s = m($i); var_dump($s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { bool $b = m($i); var_dump($b); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#;
    let expected = "int(42)\nfloat(42)\nstring(2) \"42\"\nbool(true)\n\
        int(42)\nfloat(42)\nstring(2) \"42\"\nbool(true)\n\
        Typed local $t expects int\nTyped local $f expects float\nstring(5) \"42abc\"\nbool(true)\n\
        Typed local $t expects int\nTyped local $f expects float\nstring(3) \"abc\"\nbool(true)\n\
        Typed local $t expects int\nTyped local $f expects float\n\
        Typed local $s expects string\nTyped local $b expects bool\n\
        int(2)\nfloat(2)\nstring(1) \"2\"\nbool(true)\n\
        int(1)\nfloat(1)\nstring(1) \"1\"\nbool(true)\n\
        int(1000)\nfloat(1000)\nstring(3) \"1e3\"\nbool(true)\n";
    assert_everywhere(source, expected);
}

/// A fractional float bound to an `int` local truncates after PHP's precision deprecation.
#[test]
fn test_typed_int_local_truncates_a_mixed_float_with_the_deprecation() {
    let source = r#"<?php
function m(int $i): mixed { return [1.5, 7][$i]; }
int $t = m($argc - 1);
var_dump($t);
"#;
    for optimized in [false, true] {
        let out = run(source, optimized);
        assert!(out.contains("Deprecated: Implicit conversion from float 1.5 to int loses precision"), "{out}");
        assert!(out.ends_with("int(1)\n"), "{out}");
    }
}

/// A later store converts to the declared type too, so the local never changes type; scalar
/// literals bind like arguments (`"42"` is `42`, `7` is `7.0`).
#[test]
fn test_typed_scalar_locals_keep_their_type_on_reassignment() {
    let source = r#"<?php
int $t = 1; $t = true; var_dump($t);
float $f = 7; var_dump($f); $f = $argc + 7; var_dump($f);
string $s = 5; var_dump($s); $s = 1.5; var_dump($s); $s = false; var_dump($s);
bool $b = 1; var_dump($b); $b = "0"; var_dump($b); $b = 2.5; var_dump($b);
int $n = "42"; var_dump($n); $n = "7"; var_dump($n);
float $g = "1.5"; var_dump($g);
int $k = 2.0; var_dump($k);
"#;
    let expected = "int(1)\nfloat(7)\nfloat(8)\nstring(1) \"5\"\nstring(3) \"1.5\"\nstring(0) \"\"\n\
        bool(true)\nbool(false)\nbool(true)\nint(42)\nint(7)\nfloat(1.5)\nint(2)\n";
    assert_everywhere(source, expected);
}

/// `++`/`--` on a declared `int` binds the overflowed float like an `int` parameter: past
/// `PHP_INT_MAX` it throws and the local keeps its value, while `PHP_INT_MIN - 1` rounds to
/// `-2^63`, which fits. The local used to turn into a float, and in a `for` update it still
/// did after the step bound in the body.
#[test]
fn test_typed_int_local_steps_bind_their_overflow() {
    let source = r#"<?php
function up(): void {
    int $t = PHP_INT_MAX;
    try { $t++; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
function down(): void {
    int $t = PHP_INT_MIN;
    try { $t--; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
function loop(): void {
    int $t = PHP_INT_MAX - 2;
    try { for ($i = 0; $i < 5; $i++) { $t++; } } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
function updateUp(): void {
    int $t = PHP_INT_MAX;
    int $i = 0;
    try { for (; $i < 1; $t++) { $i++; } } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
function updateDown(): void {
    int $t = PHP_INT_MIN;
    for ($i = 0; $i < 1; $t--) { $i++; }
    var_dump($t);
}
up(); down(); loop(); updateUp(); updateDown();
"#;
    let expected = "Typed local $t expects int\nint(9223372036854775807)\n\
        stored\nint(-9223372036854775808)\n\
        Typed local $t expects int\nint(9223372036854775807)\n\
        Typed local $t expects int\nint(9223372036854775807)\n\
        int(-9223372036854775808)\n";
    assert_everywhere(source, expected);
}

/// `++`/`--` on a declared `string` local binds the result back to `string` (`"9"++` stores
/// `"10"`), so the local stays a string for later stores too; a `bool` step leaves the value
/// unchanged with PHP 8's warning, and a `float` step stays a float. AOT used to store an int.
#[test]
fn test_typed_string_and_bool_local_steps_keep_their_type() {
    let source = r#"<?php
function steps(): void {
    string $s = "9"; $s++; var_dump($s);
    string $a = "a"; $a++; var_dump($a); $a = 1; var_dump($a);
    bool $b = true; $b--; var_dump($b);
    bool $c = false; $c++; var_dump($c);
    $u = true; $u--; var_dump($u);
    float $f = 1.5; $f++; var_dump($f);
}
steps();
"#;
    let expected = "string(2) \"10\"\nstring(1) \"b\"\nstring(1) \"1\"\n\
        Warning: Decrement on type bool has no effect, this will change in the next major version of PHP\n\
        bool(true)\n\
        Warning: Increment on type bool has no effect, this will change in the next major version of PHP\n\
        bool(false)\n\
        Warning: Decrement on type bool has no effect, this will change in the next major version of PHP\n\
        bool(true)\nfloat(2.5)\n";
    assert_everywhere(source, expected);
    // `eval()` runs an increment only as a statement, so the expression forms are AOT-only.
    let expressions = r#"<?php
string $p = "9"; var_dump(++$p); var_dump($p++); var_dump($p);
"#;
    for optimized in [false, true] {
        assert_eq!(
            run(expressions, optimized),
            "string(2) \"10\"\nstring(2) \"10\"\nstring(2) \"11\"\n",
            "optimized: {optimized}"
        );
    }
}

/// Under `declare(strict_types=1)` a declared `string` local's numeric step yields an int,
/// which the local refuses; a non-numeric string steps to a string and is stored.
#[test]
fn test_typed_string_local_step_follows_strict_types() {
    let source = r#"<?php
declare(strict_types=1);
function steps(): void {
    string $s = "9";
    try { $s++; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($s);
    string $a = "a"; $a++; var_dump($a);
}
steps();
"#;
    assert_everywhere(source, "Typed local $s expects string\nstring(1) \"9\"\nstring(1) \"b\"\n");
}

/// An `int|float` value (a counter past `PHP_INT_MAX`) stored into a declared `int` binds its
/// float like an `int` parameter: out of range it throws and the local keeps its value, a
/// fractional one truncates after the precision deprecation. AOT used to wrap it to
/// `PHP_INT_MIN`.
#[test]
fn test_typed_int_local_binds_an_int_or_float_value() {
    let source = r#"<?php
function take(int $n): int {
    $i = $n;
    $i++;
    int $t = 0;
    try { $t = $i; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { int $u = $i; var_dump($u); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    return $t;
}
function frac(int $n): int {
    $i = $n;
    $i++;
    $v = $n > 0 ? $i : 1.5;
    int $t = 0;
    $t = $v;
    return $t;
}
var_dump(take(PHP_INT_MAX));
var_dump(take(1));
var_dump(frac(0));
"#;
    let expected = "Typed local $t expects int\nTyped local $u expects int\nint(0)\n\
        stored\nint(2)\nint(2)\n\
        Deprecated: Implicit conversion from float 1.5 to int loses precision\nint(1)\n";
    assert_everywhere(source, expected);
}

/// In `eval()` an assignment converts into a declared scalar local, as in AOT, while a
/// `foreach` value variable keeps the validate-only path it had: neither backend converts it
/// yet, and eval used to convert every scope write.
#[test]
fn test_eval_converts_only_assignments_into_typed_locals() {
    let source = r#"<?php eval('int $t = 0; try { foreach (["42"] as $t) { var_dump($t); } } catch (TypeError $e) { echo $e->getMessage(), "\n"; } $t = "42"; var_dump($t);');"#;
    assert_eq!(run(source, true), "Typed local $t expects int\nint(42)\n");
}

/// `declare(strict_types=1)` binds a declared scalar exactly, widening only `int` to `float`,
/// and refuses every overflowed float, even `-2^63`.
#[test]
fn test_typed_scalar_locals_follow_strict_types() {
    let source = r#"<?php
declare(strict_types=1);
function m(int $i): mixed { return [42, '42', 1.5, 9.0, true][$i]; }
for ($i = 0; $i < 5; $i++) {
    try { int $t = m($i); var_dump($t); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { float $f = m($i); var_dump($f); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
float $w = 3; var_dump($w);
function down(): void {
    int $t = PHP_INT_MIN;
    try { $t--; echo "stored\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
function updateDown(): void {
    int $t = PHP_INT_MIN;
    try { for ($i = 0; $i < 1; $t--) { $i++; } } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
down();
updateDown();
"#;
    let expected = "int(42)\nfloat(42)\n\
        Typed local $t expects int\nTyped local $f expects float\n\
        Typed local $t expects int\nfloat(1.5)\n\
        Typed local $t expects int\nfloat(9)\n\
        Typed local $t expects int\nTyped local $f expects float\n\
        float(3)\nTyped local $t expects int\nint(-9223372036854775808)\n\
        Typed local $t expects int\nint(-9223372036854775808)\n";
    assert_everywhere(source, expected);
}

/// Negating `PHP_INT_MIN` promotes to the float `2^63` as in PHP, so a declared `int` local
/// refuses it instead of storing the wrapped `PHP_INT_MIN` the raw negation produced.
#[test]
fn test_int_negation_overflow_promotes_and_binds() {
    let source = r#"<?php
function negate(int $i): void {
    var_dump(is_float(-$i));
    int $t = 0;
    try { $t = -$i; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($t);
}
negate(PHP_INT_MIN);
negate(5);
"#;
    let expected = "bool(true)\nTyped local $t expects int\nint(0)\n\
        bool(false)\nint(-5)\n";
    assert_everywhere(source, expected);
}

/// The optimized declared-`int` return binds an overflowed `-2^63` like the unoptimized one
/// and PHP do, instead of throwing.
#[test]
fn test_int_return_of_a_fused_overflow_binds_an_in_range_float() {
    let source = r#"<?php
function low(int $one): int { return PHP_INT_MIN - $one; }
function high(int $one): int { return PHP_INT_MAX + $one; }
var_dump(low($argc));
try { high($argc); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#;
    for optimized in [false, true] {
        assert_eq!(
            run(source, optimized),
            "int(-9223372036854775808)\nhigh(): Return value must be of type int, float returned\n",
            "optimized: {optimized}"
        );
    }
}
