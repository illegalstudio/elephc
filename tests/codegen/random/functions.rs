//! Purpose:
//! Integration tests for the global `random` extension functions (`mt_srand`, `srand`,
//! `rand`, `mt_rand`, `mt_getrandmax`, `getrandmax`, `random_bytes`, `random_int`,
//! `lcg_value`) ported from php-src `ext/random/tests/01_functions`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Fixed seeds make every assertion deterministic and cross-checkable against php-src.
//! - Deprecation notices for `MT_RAND_PHP`/`lcg_value` go to stderr, so these fixtures
//!   assert stdout only.

use crate::support::*;

/// `mt_getrandmax()`/`getrandmax()` both report PHP's 31-bit MT19937 maximum.
#[test]
fn test_random_getrandmax_is_31_bit() {
    let out = compile_and_run(
        r#"<?php
var_dump(mt_getrandmax());
var_dump(getrandmax());
"#,
    );
    assert_eq!(out, "int(2147483647)\nint(2147483647)\n");
}

/// Reproduces php-src's MT19937 reference stream for `mt_srand(12345678)`.
#[test]
fn test_random_mt_rand_mt19937_sequence() {
    let out = compile_and_run(
        r#"<?php
mt_srand(12345678);
for ($i = 0; $i < 16; $i++) {
    echo mt_rand(), "\n";
}
$x = 0;
for ($i = 0; $i < 1024; $i++) {
    $x ^= mt_rand();
}
echo $x, "\n";
"#,
    );
    assert_eq!(
        out,
        "527860569\n1711027313\n1280820687\n688176834\n770499160\n412773096\n\
813703253\n898651287\n52508912\n757323740\n511765911\n274407457\n833082629\n\
1923803667\n1461450755\n1301698200\n1612214270\n"
    );
}

/// Reproduces php-src's historical `MT_RAND_PHP` biased stream, including its bug.
#[test]
fn test_random_mt_rand_php_mode_sequence() {
    let out = compile_and_run(
        r#"<?php
mt_srand(12345678, MT_RAND_PHP);
for ($i = 0; $i < 16; $i++) {
    echo mt_rand(), "\n";
}
$x = 0;
for ($i = 0; $i < 1024; $i++) {
    $x ^= mt_rand();
}
echo $x, "\n";
"#,
    );
    assert_eq!(
        out,
        "1614640687\n1711027313\n857485497\n688176834\n1386682158\n412773096\n\
813703253\n898651287\n2087374214\n1382556330\n1640700129\n1863374167\n\
1324097651\n1923803667\n676334965\n853386222\n1571178311\n"
    );
}

/// `MT_RAND_PHP` keeps php-src's double-based bad-scaling formula for ranged draws.
#[test]
fn test_random_mt_rand_php_mode_bad_scaling() {
    let out = compile_and_run(
        r#"<?php
mt_srand(0, MT_RAND_PHP);
var_dump(mt_rand(0, 999999999));
var_dump(mt_rand(0, 999));
"#,
    );
    assert_eq!(out, "int(448865905)\nint(592)\n");
}

/// The legacy bad-scaling formula converts the offset first, then adds the lower bound.
#[test]
fn test_random_mt_rand_php_integer_bounds() {
    let out = compile_and_run(
        r#"<?php
mt_srand(0, 1);
var_dump(mt_rand(9007199254740993, 9007199254740993));
var_dump(mt_rand(-9007199254740993, -9007199254740993));
var_dump(mt_rand(PHP_INT_MAX, PHP_INT_MAX));
var_dump(mt_rand(PHP_INT_MIN, PHP_INT_MIN));
var_dump(mt_rand(PHP_INT_MIN, PHP_INT_MIN + 10));
var_dump(rand(9007199254740993, 9007199254740993));
var_dump(rand(-9007199254740993, -9007199254740993));
"#,
    );
    assert_eq!(
        out,
        "int(9007199254740993)\n\
int(-9007199254740993)\n\
int(9223372036854775807)\n\
int(-9223372036854775808)\n\
int(-9223372036854775808)\n\
int(9007199254740993)\n\
int(-9007199254740993)\n"
    );
}

/// An unknown seed mode is silently clamped to `MT_RAND_MT19937`, like php-src.
#[test]
fn test_random_mt_srand_unknown_mode_clamps() {
    let out = compile_and_run(
        r#"<?php
mt_srand(1, 0);
var_dump(mt_rand());
mt_srand(1, 1);
var_dump(mt_rand());
mt_srand(1, 2);
var_dump(mt_rand());
mt_srand(1, 256);
var_dump(mt_rand());
"#,
    );
    assert_eq!(
        out,
        "int(895547922)\nint(1244335972)\nint(895547922)\nint(895547922)\n"
    );
}

/// `rand()` swaps inverted bounds instead of rejecting them.
#[test]
fn test_random_rand_swaps_inverted_bounds() {
    let out = compile_and_run(
        r#"<?php
$min = 10;
$max = 20;
$correct = rand($min, $max);
$incorrect = rand($max, $min);
var_dump($correct >= $min, $correct <= $max);
var_dump($incorrect >= $min, $incorrect <= $max);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}

/// `mt_rand()` rejects inverted bounds with php-src's exact `ValueError` wording.
#[test]
fn test_random_mt_rand_rejects_inverted_bounds() {
    let out = compile_and_run(
        r#"<?php
mt_srand(1234);
var_dump(mt_rand(3, 8) >= 3);
try {
    mt_rand(8, 3);
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
echo "Done.\n";
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nmt_rand(): Argument #2 ($max) must be greater than or equal to argument #1 ($min)\nDone.\n"
    );
}

/// Zero-argument and ranged draws come from the same seeded MT19937 stream.
#[test]
fn test_random_mt_rand_seeded_ranged_draws() {
    let out = compile_and_run(
        r#"<?php
mt_srand(1234);
echo mt_rand(), "\n";
echo mt_rand(0, 999), "\n";
echo mt_rand(10, 100), "\n";
$x = 0;
for ($i = 0; $i < 100; $i++) {
    $x ^= mt_rand();
}
echo $x, "\n";
mt_srand(1234, MT_RAND_PHP);
echo mt_rand(), "\n";
echo mt_rand(0, 999), "\n";
"#,
    );
    assert_eq!(out, "411284887\n171\n94\n357572096\n1741177057\n497\n");
}

/// Zero-argument `mt_rand()` stays inside PHP's `[0, 2147483647]` range.
#[test]
fn test_random_mt_rand_zero_arg_range() {
    let out = compile_and_run(
        r#"<?php
mt_srand(42);
$ok = true;
for ($i = 0; $i < 1000; $i++) {
    $v = mt_rand();
    if ($v < 0 || $v > mt_getrandmax()) {
        $ok = false;
    }
}
echo $ok ? "ok" : "bad";
"#,
    );
    assert_eq!(out, "ok");
}

/// `random_bytes()` returns exactly the requested number of bytes.
#[test]
fn test_random_bytes_lengths() {
    let out = compile_and_run(
        r#"<?php
foreach ([16, 10, 257] as $length) {
    $bytes = random_bytes($length);
    echo strlen($bytes), " ", strlen(bin2hex($bytes)), "\n";
}
"#,
    );
    assert_eq!(out, "16 32\n10 20\n257 514\n");
}

/// `random_int()` honours its inclusive bounds and the `min == max` shortcut.
#[test]
fn test_random_int_bounds_and_fixed_point() {
    let out = compile_and_run(
        r#"<?php
$ok = true;
for ($i = 0; $i < 1000; $i++) {
    $v = random_int(-10, 10);
    if (!is_int($v) || $v < -10 || $v > 10) {
        $ok = false;
    }
}
var_dump($ok);
var_dump(random_int(42, 42));
var_dump(random_int(PHP_INT_MIN, PHP_INT_MAX) >= PHP_INT_MIN);
"#,
    );
    assert_eq!(out, "bool(true)\nint(42)\nbool(true)\n");
}

/// `random_int()` rejects an inverted range with php-src's exact message.
#[test]
fn test_random_int_rejects_inverted_bounds() {
    let out = compile_and_run(
        r#"<?php
try {
    random_int(42, 0);
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "random_int(): Argument #1 ($min) must be less than or equal to argument #2 ($max)\n"
    );
}

/// `lcg_value()` stays in `[0, 1)` and advances its combined LCG.
#[test]
fn test_random_lcg_value_unit_interval() {
    let out = compile_and_run(
        r#"<?php
$ok = true;
$previous = -1.0;
$changed = false;
for ($i = 0; $i < 100; $i++) {
    $v = lcg_value();
    if ($v < 0.0 || $v >= 1.0) {
        $ok = false;
    }
    if ($v !== $previous) {
        $changed = true;
    }
    $previous = $v;
}
var_dump($ok, $changed);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\n");
}

/// `array_rand()` consumes the seeded global MT19937 stream.
#[test]
fn test_random_array_rand_uses_seeded_mt_stream() {
    let out = compile_and_run(
        r#"<?php
mt_srand(1234);
$array = range(1, 10);
var_dump(array_rand($array));
var_dump(array_rand($array));
"#,
    );
    assert_eq!(out, "int(5)\nint(1)\n");
}


/// `random_bytes()` rejects a non-positive length with php-src's `ValueError` message.
#[test]
fn test_random_bytes_rejects_non_positive_length() {
    let out = compile_and_run(
        r#"<?php
foreach ([0, -1] as $length) {
    try {
        random_bytes($length);
    } catch (ValueError $e) {
        echo $e->getMessage(), "\n";
    }
}
"#,
    );
    assert_eq!(
        out,
        "random_bytes(): Argument #1 ($length) must be greater than 0\n\
random_bytes(): Argument #1 ($length) must be greater than 0\n"
    );
}

/// `array_rand()` supports associative arrays and the multi-key form on the seeded stream.
#[test]
fn test_random_array_rand_assoc_and_multi() {
    let out = compile_and_run(
        r#"<?php
mt_srand(1234);
$list = range(1, 10);
$map = ["foo" => 0, "bar" => 1, "baz" => 2];
var_dump(array_rand($map));
var_dump(array_rand($map, 2));
var_dump(array_rand($list));
var_dump(array_rand($list, 2));
"#,
    );
    assert_eq!(
        out,
        "string(3) \"foo\"\n\
array(2) {\n  [0]=>\n  string(3) \"bar\"\n  [1]=>\n  string(3) \"baz\"\n}\n\
int(6)\n\
array(2) {\n  [0]=>\n  int(5)\n  [1]=>\n  int(6)\n}\n"
    );
}

/// `array_rand()` validates the array and the requested key count like php-src.
#[test]
fn test_random_array_rand_errors() {
    let out = compile_and_run(
        r#"<?php
try {
    $empty = array_fill(0, 0, 0);
    array_rand($empty);
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
foreach ([0, 4] as $num) {
    try {
        array_rand([1, 2, 3], $num);
    } catch (ValueError $e) {
        echo $e->getMessage(), "\n";
    }
}
"#,
    );
    assert_eq!(
        out,
        "array_rand(): Argument #1 ($array) must not be empty\n\
array_rand(): Argument #2 ($num) must be between 1 and the number of elements in argument #1 ($array)\n\
array_rand(): Argument #2 ($num) must be between 1 and the number of elements in argument #1 ($array)\n"
    );
}

/// String callables reach the same multi-key implementation as direct calls.
#[test]
fn test_random_array_rand_string_callables() {
    let out = compile_and_run(
        r#"<?php
mt_srand(0);
var_dump(call_user_func("array_rand", [42]));
var_dump(call_user_func("array_rand", [10, 20, 30], 2));
$f = "array_rand";
var_dump($f(["x" => 1, "y" => 2]));
var_dump(call_user_func_array("array_rand", [[42]]));
var_dump(call_user_func_array("array_rand", [["a" => 1, "b" => 2, "c" => 3], 2]));
"#,
    );
    assert_eq!(
        out,
        "int(0)\n\
array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n\
string(1) \"y\"\n\
int(0)\n\
array(2) {\n  [0]=>\n  string(1) \"a\"\n  [1]=>\n  string(1) \"c\"\n}\n"
    );
}

/// String callables keep the helper's element layout for float-valued arrays.
#[test]
fn test_random_array_rand_string_callables_float_values() {
    let out = compile_and_run(
        r#"<?php
mt_srand(7);
var_dump(call_user_func("array_rand", [1.5, 2.5, 3.5]));
var_dump(call_user_func_array("array_rand", [["a" => 1.5, "b" => 2.5, "c" => 3.5], 2]));
"#,
    );
    assert_eq!(
        out,
        "int(0)\narray(2) {\n  [0]=>\n  string(1) \"a\"\n  [1]=>\n  string(1) \"c\"\n}\n"
    );
}

/// A callable name folded from string literals reaches the same implementation.
#[test]
fn test_random_array_rand_folded_callable_name() {
    let out = compile_and_run(
        r#"<?php
mt_srand(0);
var_dump(call_user_func("array" . "_rand", [10, 20, 30], 2));
var_dump(call_user_func_array("array" . "_rand", [["a" => 1, "b" => 2, "c" => 3], 2]));
var_dump(call_user_func("arr" . "ay" . "_rand", [42]));
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  int(0)\n  [1]=>\n  int(1)\n}\n\
array(2) {\n  [0]=>\n  string(1) \"b\"\n  [1]=>\n  string(1) \"c\"\n}\n\
int(0)\n"
    );
}

/// A runtime-selected `array_rand` name reaches the injected helper through the wrapper.
#[test]
fn test_random_array_rand_runtime_selected_callable() {
    let out = compile_and_run(
        r#"<?php
mt_srand(0);
$f = $argc > 1 ? $argv[1] : "array_rand";
var_dump($f([10, 20, 30], 2));
var_dump(call_user_func($f, ["a" => 1, "b" => 2, "c" => 3], 2));
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  int(0)\n  [1]=>\n  int(1)\n}\n\
array(2) {\n  [0]=>\n  string(1) \"b\"\n  [1]=>\n  string(1) \"c\"\n}\n"
    );
}

/// A runtime-selected `array_rand` name still reports PHP's argument errors.
#[test]
fn test_random_array_rand_runtime_selected_invalid_argument() {
    let out = compile_and_run(
        r#"<?php
mt_srand(0);
$f = $argc > 1 ? $argv[1] : "array_rand";
try {
    $f("nope");
} catch (TypeError $e) {
    echo $e->getMessage(), "
";
}
try {
    $f([1, 2, 3], 4);
} catch (ValueError $e) {
    echo $e->getMessage(), "
";
}
"#,
    );
    assert_eq!(
        out,
        "array_rand(): Argument #1 ($array) must be of type array, string given\n\
array_rand(): Argument #2 ($num) must be between 1 and the number of elements in argument #1 ($array)\n"
    );
}

/// A runtime-selected `array_rand` name reports a bool argument as `true`/`false`, like
/// PHP 8.3+'s `zend_zval_value_name()`.
#[test]
fn test_random_array_rand_runtime_selected_bool_argument() {
    let out = compile_and_run(
        r#"<?php
$f = 'array_' . 'rand';
foreach ([true, false] as $v) {
    try {
        $f($v);
    } catch (TypeError $e) {
        echo $e->getMessage(), "
";
    }
}
"#,
    );
    assert_eq!(
        out,
        "array_rand(): Argument #1 ($array) must be of type array, true given\n\
array_rand(): Argument #1 ($array) must be of type array, false given\n"
    );
}

/// Generated `array_rand` calls clean up their hidden collector in capture mode.
#[test]
fn test_random_array_rand_generated_calls_release_collector() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function capture(): array { return debug_backtrace(); }
capture();
mt_srand(0);
$f = "array_rand";
for ($i = 0; $i < 100; $i++) {
    $f([10, 20, 30]);
}
for ($i = 0; $i < 100; $i++) {
    call_user_func("array_rand", [10, 20, 30]);
}
$dynamic = $argc > 1 ? $argv[1] : "array_rand";
for ($i = 0; $i < 100; $i++) {
    $dynamic([10, 20, 30]);
}
for ($i = 0; $i < 100; $i++) {
    try { $dynamic([], 1); } catch (ValueError) {}
}
for ($i = 0; $i < 100; $i++) {
    try { $dynamic("nope"); } catch (TypeError) {}
}
echo "done\n";
"#,
    );
    assert_eq!(out.stdout, "done\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// `array_rand()` and `Randomizer::pickArrayKeys()` consume the same Mt19937 stream.
#[test]
fn test_random_array_rand_matches_pick_array_keys() {
    let out = compile_and_run(
        r#"<?php
$map = ["foo" => 0, "bar" => 1, "baz" => 2];
$list = range(1, 10);

mt_srand(1234);
$mapOne = array_rand($map, 1);
$mapTwo = array_rand($map, 2);
$listOne = array_rand($list, 1);
$listTwo = array_rand($list, 2);

function pick(Random\Randomizer $r, array $array, int $num): array {
    return $r->pickArrayKeys($array, $num);
}
$r = new Random\Randomizer(new Random\Engine\Mt19937(1234));
[$mapPickOne] = pick($r, $map, 1);
$mapPickTwo = pick($r, $map, 2);
[$listPickOne] = pick($r, $list, 1);
$listPickTwo = pick($r, $list, 2);

var_dump(
    $mapOne === $mapPickOne,
    $mapTwo === $mapPickTwo,
    $listOne === $listPickOne,
    $listTwo === $listPickTwo,
);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}


/// The random constants are predefined, so a program that only reads them needs no prelude.
#[test]
fn test_random_constants_are_always_available() {
    let out = compile_and_run(
        r#"<?php
var_dump(MT_RAND_MT19937, MT_RAND_PHP);
"#,
    );
    assert_eq!(out, "int(0)\nint(1)\n");
}

/// `shuffle()` consumes the seeded global Mt19937 stream on every target.
#[test]
fn test_random_shuffle_uses_seeded_mt_stream() {
    let out = compile_and_run(
        r#"<?php
mt_srand(1234);
$array = range(1, 5);
shuffle($array);
var_dump($array);
"#,
    );
    assert_eq!(
        out,
        "array(5) {\n  [0]=>\n  int(3)\n  [1]=>\n  int(2)\n  [2]=>\n  int(5)\n  [3]=>\n  int(4)\n  [4]=>\n  int(1)\n}\n"
    );
}

/// First-class `array_rand(...)` callables use the multi-key prelude implementation.
#[test]
fn test_random_array_rand_first_class_callable() {
    let out = compile_and_run(
        r#"<?php
$pick = array_rand(...);
$list = range(1, 10);
var_dump(is_int($pick($list)));
var_dump(count($pick($list, 2)));
"#,
    );
    assert_eq!(out, "bool(true)\nint(2)\n");
}


/// Dynamic calls through a function-name string still inject the prelude.
#[test]
fn test_random_dynamic_function_name_injects_prelude() {
    let out = compile_and_run(
        r#"<?php
$bytes = "random_bytes";
echo strlen($bytes(16)), "\n";
$max = "mt_getrandmax";
var_dump($max());
"#,
    );
    assert_eq!(out, "16\nint(2147483647)\n");
}

/// Reading `MT_RAND_PHP` emits PHP 8.3's constant-level deprecation at run time.
#[test]
fn test_random_mt_rand_php_constant_read_deprecation() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
echo MT_RAND_PHP, "\n";
"#,
    );
    assert_eq!(out.stdout, "1\n");
    assert!(
        out.stderr.contains(
            "Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937"
        ),
        "{}",
        out.stderr
    );
    // The diagnostic belongs to the read, not to a synthetic prelude helper span.
    assert!(
        out.stderr.contains("on line 2"),
        "the deprecation must report the read's own line: {}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("on line 1000"),
        "the deprecation leaked a synthetic span: {}",
        out.stderr
    );
}

/// `MT_RAND_PHP` in constant expressions deprecates at runtime, where PHP evaluates it.
#[test]
fn test_random_mt_rand_php_constant_expressions_deprecate_at_runtime() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", basename($file), ":", $line, " ", $message, "\n";
    return true;
});
const X = MT_RAND_PHP;
class C { const Y = MT_RAND_PHP; }
enum E: int {
    case A = MT_RAND_PHP;
}
#[Attribute] class A { public function __construct(public int $v) {} }
#[A(
    MT_RAND_PHP
)] class Marked {}
function f(
    int $v = MT_RAND_PHP
): int { return $v; }
echo "start ", X, "\n";
echo C::Y, " ", C::Y, "\n";
echo f(), " ", f(), "\n";
echo E::A->value, " ", E::A->value, "\n";
$a = (new ReflectionClass(Marked::class))->getAttributes()[0];
var_dump($a->getArguments());
var_dump($a->newInstance()->v);
var_dump($a->newInstance()->v);
mt_srand(0, MT_RAND_PHP);
echo mt_rand(0, 10), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "8192 test.php:6 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "start 1\n",
            "8192 test.php:19 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "1 1\n",
            "8192 test.php:16 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "1 1\n",
            "8192 test.php:9 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "1 1\n",
            "8192 test.php:23 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "array(1) {\n  [0]=>\n  int(1)\n}\n",
            "8192 test.php:12 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "int(1)\n",
            "8192 test.php:12 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "int(1)\n",
            "8192 test.php:26 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n",
            "8192 test.php:26 The MT_RAND_PHP variant of Mt19937 is deprecated\n",
            "4\n"
        )
    );
}

/// `static::CONST` with a descendant override reports the fetch site, not the declaration.
#[test]
fn test_random_mt_rand_php_late_static_override_reports_fetch_site() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
class A {
    const X = MT_RAND_PHP;
    public static function get(): int { return static::X; }
}
class B extends A { const X = 7; }
echo A::get(), "\n";
echo B::get(), "\n";
"#,
    );
    assert_eq!(out, "8192 8\n1\n7\n");
}

/// `self::cases()`/`static::cases()` materialize the same case table and raise the notice.
#[test]
fn test_random_mt_rand_php_enum_self_and_static_table_notice() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
enum E: int {
    case A = MT_RAND_PHP;
    public static function viaSelf(): array { return self::cases(); }
    public static function viaStatic(): array { return static::cases(); }
}
var_dump(E::viaSelf()[0]->value);
var_dump(E::viaStatic()[0]->value);
"#,
    );
    assert_eq!(out, "8192 7\nint(1)\nint(1)\n");
}

/// `from()`/`tryFrom()`/`cases()` materialize the case table and raise its deprecation once.
#[test]
fn test_random_mt_rand_php_enum_table_materialization_deprecates() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
enum E: int {
    case A = MT_RAND_PHP;
}
echo "before\n";
var_dump(E::from(1)->value);
var_dump(E::cases()[0]->value);
"#,
    );
    assert_eq!(out, "before\n8192 7\nint(1)\nint(1)\n");
}

/// Main-file notices name the same canonical file as `__FILE__`, symlink included.
#[test]
fn test_random_diagnostics_name_the_canonical_entry_file() {
    let out = compile_and_run_files(
        &[(
            "main.php",
            "<?php\nset_error_handler(function (int $level, string $message, string $file, int $line): bool {\n    echo ($file === __FILE__ ? \"same\" : \"diff\"), \" \", $line, \"\\n\";\n    return true;\n});\nclass C { const Y = MT_RAND_PHP; }\nlcg_value();\necho C::Y, \"\\n\";\n",
        )],
        "main.php",
    );
    assert_eq!(out, "same 7\nsame 8\n1\n");
}

/// Prelude-raised notices name the included file that called the prelude function.
#[test]
fn test_random_prelude_notices_report_the_included_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nset_error_handler(function (int $level, string $message, string $file, int $line): bool {\n    echo $level, \" \", basename($file), \":\", $line, \" \", $message, \"\\n\";\n    return true;\n});\nrequire __DIR__ . '/lib/random_calls.php';\nrandom_calls();\n",
            ),
            (
                "lib/random_calls.php",
                "<?php\nclass Holder {\n    const MODE = MT_RAND_PHP;\n}\nfunction random_calls(): void {\n    lcg_value();\n    mt_srand(0, 1);\n    echo Holder::MODE, \"\\n\";\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(
        out,
        "8192 random_calls.php:6 Function lcg_value() is deprecated since 8.4, use \\Random\\Randomizer::getFloat() instead\n\
8192 random_calls.php:7 The MT_RAND_PHP variant of Mt19937 is deprecated\n\
8192 random_calls.php:8 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n\
1\n"
    );
}

/// `MT_RAND_PHP` reads in `switch` cases and `match` arms deprecate where they are written.
#[test]
fn test_random_mt_rand_php_switch_and_match_reads() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
switch (1) {
    case MT_RAND_PHP:
        echo "switch\n";
        break;
}
echo match (1) {
    MT_RAND_PHP => "match\n",
    default => "other\n",
};
"#,
    );
    assert_eq!(out.stdout, "switch\nmatch\n");
    assert!(out.stderr.contains("on line 3"), "{}", out.stderr);
    assert!(out.stderr.contains("on line 8"), "{}", out.stderr);
    assert!(!out.stderr.contains("on line 1000"), "{}", out.stderr);
}

/// Notices raised inside prelude-implemented functions report the user's call site.
#[test]
fn test_random_prelude_notices_report_the_call_site() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo basename($file), ":", $line, " ", $message, "\n";
    return true;
});
lcg_value();
mt_srand(0, MT_RAND_PHP);
new Random\Engine\Mt19937(0, MT_RAND_PHP);
trigger_error("user", E_USER_NOTICE);
function inner(): void {
    trigger_error("inner", E_USER_NOTICE);
}
inner();
"#,
    );
    assert_eq!(
        out,
        "test.php:6 Function lcg_value() is deprecated since 8.4, use \\Random\\Randomizer::getFloat() instead\n\
test.php:7 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n\
test.php:7 The MT_RAND_PHP variant of Mt19937 is deprecated\n\
test.php:8 Constant MT_RAND_PHP is deprecated since 8.3, as it uses a biased non-standard variant of Mt19937\n\
test.php:8 The MT_RAND_PHP variant of Mt19937 is deprecated\n\
test.php:9 user\n\
test.php:11 inner\n"
    );
}

/// Passing `MT_RAND_PHP` as a mode emits the constant deprecation and the variant notice.
#[test]
fn test_random_mt_rand_php_mode_argument_deprecations() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
mt_srand(0, MT_RAND_PHP);
var_dump(mt_rand(0, 999999999));
"#,
    );
    assert_eq!(out.stdout, "int(448865905)\n");
    assert!(
        out.stderr
            .contains("Constant MT_RAND_PHP is deprecated since 8.3"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("The MT_RAND_PHP variant of Mt19937 is deprecated"),
        "{}",
        out.stderr
    );
}

/// The literal `1` selects the mode without claiming a deprecated-constant read.
#[test]
fn test_random_mt_rand_php_literal_mode_has_no_constant_deprecation() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
mt_srand(0, 1);
var_dump(mt_rand(0, 999999999));
"#,
    );
    assert_eq!(out.stdout, "int(448865905)\n");
    assert!(
        !out.stderr.contains("Constant MT_RAND_PHP is deprecated"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("The MT_RAND_PHP variant of Mt19937 is deprecated"),
        "{}",
        out.stderr
    );
}

/// `MT_RAND_PHP` remains usable inside a constant expression (no function-call lowering).
#[test]
fn test_random_mt_rand_php_constant_expression() {
    let out = compile_and_run(
        r#"<?php
const RANDOM_MODE = MT_RAND_PHP;
var_dump(RANDOM_MODE);
"#,
    );
    assert_eq!(out, "int(1)\n");
}

/// `random_bytes()` reports its argument count at run time like PHP, including dynamic calls.
#[test]
fn test_random_bytes_runtime_arity_errors() {
    let out = compile_and_run(
        r#"<?php
foreach ([
    fn() => random_bytes(),
    fn() => random_bytes(1, 2),
    function () { $f = "random_bytes"; return $f(); },
    function () { $f = "random_bytes"; return $f(1, 2); },
    function () { $f = "random_bytes"; return $f(1, 2, 3); },
    function () { $f = random_bytes(...); return $f(); },
    fn() => call_user_func("random_bytes"),
    fn() => call_user_func_array("random_bytes", [1, 2]),
] as $case) {
    try {
        $case();
        echo "no error\n";
    } catch (ArgumentCountError $e) {
        echo $e->getMessage(), "\n";
    }
}
$f = "random_bytes";
var_dump(strlen($f(16)));
"#,
    );
    assert_eq!(
        out,
        "random_bytes() expects exactly 1 argument, 0 given\n\
random_bytes() expects exactly 1 argument, 2 given\n\
random_bytes() expects exactly 1 argument, 0 given\n\
random_bytes() expects exactly 1 argument, 2 given\n\
random_bytes() expects exactly 1 argument, 3 given\n\
random_bytes() expects exactly 1 argument, 0 given\n\
random_bytes() expects exactly 1 argument, 0 given\n\
random_bytes() expects exactly 1 argument, 2 given\n\
int(16)\n"
    );
}

/// `random_bytes()` rejects unknown named parameters with PHP's `Error`, before arity.
#[test]
fn test_random_bytes_rejects_unknown_named_parameters() {
    let out = compile_and_run(
        r#"<?php
foreach ([
    fn() => random_bytes(foo: 1),
    fn() => random_bytes(16, foo: 1),
    function () { $f = "random_bytes"; return $f(foo: 1); },
] as $case) {
    try {
        $case();
        echo "no error\n";
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
var_dump(strlen(random_bytes(length: 16)));
var_dump(strlen(random_bytes(...[16])));
"#,
    );
    assert_eq!(
        out,
        "Error: Unknown named parameter $foo\n\
Error: Unknown named parameter $foo\n\
Error: Unknown named parameter $foo\n\
int(16)\n\
int(16)\n"
    );
}

/// A statically empty unpack keeps a valid one-argument `random_bytes()` call valid.
#[test]
fn test_random_bytes_accepts_empty_unpack() {
    let out = compile_and_run(
        r#"<?php
var_dump(strlen(random_bytes(16, ...[])));
"#,
    );
    assert_eq!(out, "int(16)\n");
}

/// A namespaced user function named `random_bytes` is not the PHP builtin.
#[test]
fn test_random_bytes_namespaced_user_function_is_not_rewritten() {
    let out = compile_and_run(
        r#"<?php
namespace App {
    function random_bytes(int $first, int $second): string {
        return "user:" . $first . ":" . $second;
    }
}
namespace {
    echo \App\random_bytes(1, 2), "\n";
}
"#,
    );
    assert_eq!(out, "user:1:2\n");
}

/// Reflection constant reads share the enum case's once-per-declaration deprecation.
#[test]
fn test_random_mt_rand_php_reflection_constant_notice() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
enum E: int { case A = MT_RAND_PHP; case B = 2; }
$rc = new ReflectionClass(E::class);
var_dump($rc->getConstant('A')->value);
$name = 'A';
var_dump($rc->getConstant($name)->value);
var_dump($rc->getConstants()['A']->value);
var_dump(E::A->value);
"#,
    );
    assert_eq!(out, "8192 6\nint(1)\nint(1)\nint(1)\nint(1)\n");
}

/// `getConstants()` materializes the whole case table and raises the same guarded notice.
#[test]
fn test_random_mt_rand_php_reflection_get_constants_notice() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
enum E: int { case A = MT_RAND_PHP; case B = 2; }
$rc = (new ReflectionClass(E::class));
var_dump(count($rc->getConstants()));
var_dump(count($rc->getConstants()));
var_dump(E::A->value);
"#,
    );
    assert_eq!(out, "8192 6\nint(2)\nint(2)\nint(1)\n");
}

/// Reflection reads materialize ordinary class constants and share their guarded notice.
#[test]
fn test_random_mt_rand_php_reflection_class_constant_notice() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
class C { const X = MT_RAND_PHP; const Y = MT_RAND_PHP; const Z = 3; }
$rc = new ReflectionClass(C::class);
var_dump($rc->getConstant('X'));
$name = 'Y';
var_dump($rc->getConstant($name));
var_dump($rc->getConstants()['Z']);
var_dump(C::X);
"#,
    );
    assert_eq!(out, "8192 8\n8192 8\nint(1)\nint(1)\nint(3)\nint(1)\n");
}

/// `getConstants()` reports each deprecated class constant once, at the reflection call.
#[test]
fn test_random_mt_rand_php_reflection_get_constants_class_notice() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
class C { const X = MT_RAND_PHP; const Y = MT_RAND_PHP; }
$rc = new ReflectionClass(C::class);
var_dump(count($rc->getConstants()));
var_dump(C::X);
"#,
    );
    assert_eq!(out, "8192 8\n8192 8\nint(2)\nint(1)\n");
}

/// Alias chains deprecate once at the original declaration and read the folded value.
#[test]
fn test_random_mt_rand_php_alias_chain_deprecates_once() {
    let alias = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
const Y = MT_RAND_PHP;
const X = Y;
echo X, " ", X, "\n";
"#,
    );
    assert_eq!(alias, "8192 6\n1 1\n");

    let chain = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
const Z = MT_RAND_PHP;
const Y = Z;
const X = Y;
echo X, "\n";
"#,
    );
    assert_eq!(chain, "8192 6\n1\n");
}

/// A namespace-qualified alias keeps the global declaration's single notice.
#[test]
fn test_random_mt_rand_php_namespaced_alias_deprecates_once() {
    let out = compile_and_run(
        r#"<?php
namespace App;
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo $level, " ", $line, "\n";
    return true;
});
const Y = MT_RAND_PHP;
const X = Y;
echo X, "\n";
"#,
    );
    assert_eq!(out, "8192 7\n1\n");
}
