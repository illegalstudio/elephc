//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of regressions builtins misc, including function exists builtin, spread mixed with regular args, and implode integer array.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies `function_exists("strlen")` returns `"yes"` for built-in PHP functions.
#[test]
fn test_var_dump_array_int_elements() {
    // Regression: var_dump used to print "array(N) {\n}\n" with no
    // element bodies. Indexed int arrays now walk through
    // __rt_var_dump_array_int and emit per-element "  [N]=>\n  int(V)\n".
    let out = compile_and_run(
        r#"<?php
$a = [10, 20, 30];
var_dump($a);
"#,
    );
    assert_eq!(out, "array(3) {\n  [0]=>\n  int(10)\n  [1]=>\n  int(20)\n  [2]=>\n  int(30)\n}\n");
}

/// Regression: `var_dump` on an associative array (hash) used to print just
/// `array(N) {\n}\n` with no entries. It now walks the hash via
/// `__rt_var_dump_hash`, formatting string keys as `["key"]=>` and the scalar
/// value beneath. Output matches PHP exactly (cross-checked with `php -r`).
#[test]
fn test_var_dump_hash_string_keys() {
    let out = compile_and_run(r#"<?php var_dump(["a" => 1, "b" => 2, "c" => 3]);"#);
    assert_eq!(
        out,
        "array(3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(3)\n}\n"
    );
}

/// Regression: `var_dump` on an integer-keyed hash renders keys as `[N]=>`
/// (no quotes), matching PHP.
#[test]
fn test_var_dump_hash_int_keys() {
    let out = compile_and_run(r#"<?php var_dump([10 => "x", 20 => "y"]);"#);
    assert_eq!(
        out,
        "array(2) {\n  [10]=>\n  string(1) \"x\"\n  [20]=>\n  string(1) \"y\"\n}\n"
    );
}

/// Regression: `var_dump` on a heterogeneous hash formats each scalar value by
/// its runtime tag (int/string/float/bool) and renders null entries as `NULL`.
#[test]
fn test_var_dump_hash_heterogeneous_values() {
    let out = compile_and_run(
        r#"<?php var_dump(["name" => "Alice", "age" => 30, "score" => 4.5, "ok" => true, "nil" => null]);"#,
    );
    assert_eq!(
        out,
        "array(5) {\n  [\"name\"]=>\n  string(5) \"Alice\"\n  [\"age\"]=>\n  int(30)\n  [\"score\"]=>\n  float(4.5)\n  [\"ok\"]=>\n  bool(true)\n  [\"nil\"]=>\n  NULL\n}\n"
    );
}

/// Regression: a nested array value inside a hash is dumped RECURSIVELY, indented
/// one level (2 spaces) deeper than its `["inner"]=>` key line, with its closing
/// brace back at the key's indent. It used to fall back to `NULL`. The
/// surrounding scalar entries still format correctly. Output matches PHP exactly.
#[test]
fn test_var_dump_hash_nested_value_recurses() {
    let out = compile_and_run(r#"<?php var_dump(["x" => 5, "inner" => [1, 2], "y" => 7]);"#);
    assert_eq!(
        out,
        concat!(
            "array(3) {\n",
            "  [\"x\"]=>\n",
            "  int(5)\n",
            "  [\"inner\"]=>\n",
            "  array(2) {\n",
            "    [0]=>\n",
            "    int(1)\n",
            "    [1]=>\n",
            "    int(2)\n",
            "  }\n",
            "  [\"y\"]=>\n",
            "  int(7)\n",
            "}\n",
        )
    );
}

/// Regression: a hash reached through a boxed `Mixed` value (e.g. an associative
/// array read out of a heterogeneous array, the shape that builtins like
/// `getdate()`/`DateTimeZone::getLocation()` return) is walked by the hash
/// formatter after the Mixed unbox, instead of printing the empty array shell.
#[test]
fn test_var_dump_mixed_boxed_hash() {
    let out = compile_and_run(
        r#"<?php
$outer = ["h" => ["a" => 1, "b" => 2], "n" => 9];
var_dump($outer["h"]);
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n"
    );
}

/// Verifies compiled PHP output for var dump array bool elements.
#[test]
fn test_var_dump_array_bool_elements() {
    // Phase 11 follow-up: var_dump([true, false, ...]) walks via
    // __rt_var_dump_array_bool, emitting per-element bool(true|false).
    let out = compile_and_run(
        r#"<?php
$a = [true, false, true];
var_dump($a);
"#,
    );
    assert_eq!(out, "array(3) {\n  [0]=>\n  bool(true)\n  [1]=>\n  bool(false)\n  [2]=>\n  bool(true)\n}\n");
}

/// Verifies compiled PHP output for var dump array float elements.
#[test]
fn test_var_dump_array_float_elements() {
    // Phase 11 follow-up: var_dump([1.5, 2.75, 3.0]) walks via
    // __rt_var_dump_array_float, formatting each f64 through __rt_ftoa.
    let out = compile_and_run(
        r#"<?php
$a = [1.5, 2.75, 3.0];
var_dump($a);
"#,
    );
    assert_eq!(out, "array(3) {\n  [0]=>\n  float(1.5)\n  [1]=>\n  float(2.75)\n  [2]=>\n  float(3)\n}\n");
}

/// Verifies compiled PHP output for var dump array str elements.
#[test]
fn test_var_dump_array_str_elements() {
    // Same regression as test_var_dump_array_int_elements but for
    // indexed string arrays — walks via __rt_var_dump_array_str and
    // emits `  [N]=>\n  string(LEN) "VAL"\n` per element.
    let out = compile_and_run(
        r#"<?php
$a = ["hello", "world"];
var_dump($a);
"#,
    );
    assert_eq!(out, "array(2) {\n  [0]=>\n  string(5) \"hello\"\n  [1]=>\n  string(5) \"world\"\n}\n");
}

/// Verifies compiled PHP output for function exists builtin.
#[test]
fn test_function_exists_builtin() {
    let out = compile_and_run(r#"<?php echo function_exists("strlen") ? "yes" : "no";"#);
    assert_eq!(out, "yes");
}

/// Verifies spread arguments (`...$rest`) work correctly when mixed with regular positional args in a user-defined function call.
#[test]
fn test_spread_mixed_with_regular_args() {
    let out = compile_and_run(
        r#"<?php
function add3($a, $b, $c) { return $a + $b + $c; }
$rest = [20, 30];
echo add3(10, ...$rest);
"#,
    );
    assert_eq!(out, "60");
}

// Issue #17: Braceless single-statement bodies — verifies `implode` works with integer arrays.

/// Regression test for Issue #17: `implode` must correctly join integer array elements into a comma-separated string.
#[test]
fn test_implode_int_array() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
echo implode(", ", $a);
"#,
    );
    assert_eq!(out, "1, 2, 3");
}

/// Verifies an OBJECT element of a boxed array renders through its own `__toString`.
///
/// `implode()` converts each element with `__rt_mixed_cast_string`, whose tag dispatch had no
/// object arm, so an object fell into the "unsupported" arm and joined as the EMPTY string --
/// silently, with no warning and no crash. Every other string context was already correct
/// (`echo`, `(string)`, concatenation, interpolation and `sprintf("%s")` all print `S7`), which
/// is what made the gap easy to miss.
///
/// The selector comes from `count($argv)` on purpose: with a literal the optimizer folds the
/// branch and narrows `pick()` back to `S`, and the fixture then exercises the STATIC object
/// path instead of the boxed one it is meant to cover. `Child` is here because the dense table
/// must resolve an INHERITED method, not just a concrete one.
///
/// A class that publishes no `__toString` is deliberately absent: PHP raises
/// `Error: Object of class X could not be converted to string` there, while elephc still
/// renders it as an empty field. That gap predates this arm and is unchanged by it, so pinning
/// it here would record elephc's answer as though it were PHP's.
#[test]
fn test_implode_boxed_object_element_uses_tostring() {
    let out = compile_and_run(
        r#"<?php
class S {
    public int $n = 0;
    public function __toString(): string { return "S" . $this->n; }
}
class Child extends S {}

function pick(int $k): mixed {
    if ($k === 0) { $s = new S(); $s->n = 7; return $s; }
    if ($k === 1) { $c = new Child(); $c->n = 9; return $c; }
    return 42;
}

$k = count($argv) - 1;
$a = [pick($k), pick($k + 1), pick($k + 2)];
echo implode("|", $a);
"#,
    );
    assert_eq!(out, "S7|S9|42");
}

/// Verifies the `__toString` result is owned exactly once: neither leaked nor freed twice.
///
/// The method's return belongs to the method, so the arm persists it and releases the original
/// only when `__rt_str_persist` hands back a different block -- the ownership dance
/// `__rt_sprintf_mixed_string` already performs. Getting it wrong leaks one string per element,
/// which only a repeated fixture makes visible.
///
/// The selector is the LOOP COUNTER rather than `count($argv)`: reading `$argv` materializes it
/// and leaves it alive at exit, which is two live blocks of its own and would drown the signal
/// this fixture exists to read. `$i % 2` is equally opaque to the optimizer and allocates
/// nothing, so a clean summary here means exactly what it says.
///
/// The total is load-bearing: with the object arm missing, every `S` element joins as empty and
/// the 200 even iterations contribute 2 bytes instead of 8, for 1000 rather than 1600.
#[test]
fn test_implode_boxed_object_element_is_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S {
    public int $n = 0;
    public function __toString(): string { return "S" . $this->n; }
}

function pick(int $k): mixed {
    if ($k === 0) { $s = new S(); $s->n = 7; return $s; }
    return 42;
}

$total = 0;
for ($i = 0; $i < 200; $i++) {
    $sel = $i % 2;
    $a = [pick($sel), pick($sel), pick($sel)];
    $total += strlen(implode(",", $a));
}
echo $total;
"#,
    );
    assert_eq!(out.stdout, "1600", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("leak summary: clean"),
        "a __toString element must be owned exactly once: {}",
        out.stderr
    );
}

/// Verifies >32 local variables do not cause stur/ldur offset overflow (Issue #22 regression).
/// Generates 50 integer variables, initializes each with its index, then sums $v0 + $v49 = 0 + 49 = 49.
#[test]
fn test_many_local_vars() {
    let mut php = String::from("<?php\nfunction f() {\n");
    for i in 0..50 {
        php.push_str(&format!("$v{} = {};\n", i, i));
    }
    // Sum some vars to ensure they're stored/loaded correctly
    php.push_str("echo $v0 + $v49;\n");
    php.push_str("}\nf();\n");
    let out = compile_and_run(&php);
    assert_eq!(out, "49");
}

/// Verifies `round(1.55, 1)` returns `"1.6"` (banker's rounding at 0.005 boundary).
#[test]
fn test_round_precision_1() {
    let out = compile_and_run("<?php echo round(1.55, 1);");
    assert_eq!(out, "1.6");
}

/// Verifies `round(3.14159, 2)` returns `"3.14"` (truncation at second decimal).
#[test]
fn test_round_precision_2() {
    let out = compile_and_run("<?php echo round(3.14159, 2);");
    assert_eq!(out, "3.14");
}

/// Verifies `rtrim("hello...", ".")` strips the trailing mask `"..."` and returns `"hello"`.
#[test]
fn test_rtrim_mask() {
    let out = compile_and_run(r#"<?php echo rtrim("hello...", ".");"#);
    assert_eq!(out, "hello");
}

/// Verifies `ltrim("000123", "0")` strips the leading zeros and returns `"123"`.
#[test]
fn test_ltrim_mask() {
    let out = compile_and_run(r#"<?php echo ltrim("000123", "0");"#);
    assert_eq!(out, "123");
}

/// Verifies `trim("**hello**", "*")` strips both leading and trailing asterisks and returns `"hello"`.
#[test]
fn test_trim_mask() {
    let out = compile_and_run(r#"<?php echo trim("**hello**", "*");"#);
    assert_eq!(out, "hello");
}

/// Verifies default trim masks remove vertical tabs but preserve form-feed bytes.
#[test]
fn test_trim_default_mask_preserves_form_feed() {
    let out = compile_and_run(r#"<?php echo "[" . trim("\x0b\x0c value \x0c\x0b") . "]";"#);
    assert_eq!(out, "[\x0c value \x0c]");
}

/// Verifies default ltrim masks remove a leading vertical tab but preserve form feed.
#[test]
fn test_ltrim_default_mask_preserves_form_feed() {
    let out = compile_and_run(r#"<?php echo "[" . ltrim("\x0b\x0c value") . "]";"#);
    assert_eq!(out, "[\x0c value]");
}

/// Verifies default rtrim masks remove a trailing vertical tab but preserve form feed.
#[test]
fn test_rtrim_default_mask_preserves_form_feed() {
    let out = compile_and_run(r#"<?php echo "[" . rtrim("value \x0c\x0b") . "]";"#);
    assert_eq!(out, "[value \x0c]");
}

/// Verifies explicit trim masks remain exact and do not strip form-feed unless requested.
#[test]
fn test_trim_explicit_mask_keeps_form_feed_when_omitted() {
    let out = compile_and_run(r#"<?php echo "[" . trim("\x0c value \x0c", " ") . "]";"#);
    assert_eq!(out, "[\x0c value \x0c]");
}

/// Verifies `chop()` behaves as PHP's alias for `rtrim()` for its default vertical-tab mask.
#[test]
fn test_chop_alias_preserves_default_form_feed() {
    let out = compile_and_run(r#"<?php echo "[" . chop("value\x0c\x0b") . "]";"#);
    assert_eq!(out, "[value\x0c]");
}

/// Verifies `chop()` participates in case-insensitive namespaced builtin fallback.
#[test]
fn test_chop_case_insensitive_namespaced_builtin() {
    let out = compile_and_run(
        r#"<?php
namespace Demo;
echo ChOp("value\x0b");
"#,
    );
    assert_eq!(out, "value");
}

/// Verifies `min(3, 1, 2)` returns `"1"` (smallest of three integers).
#[test]
fn test_min_three_args() {
    let out = compile_and_run("<?php echo min(3, 1, 2);");
    assert_eq!(out, "1");
}

/// Verifies `max(1, 3, 2)` returns `"3"` (largest of three integers).
#[test]
fn test_max_three_args() {
    let out = compile_and_run("<?php echo max(1, 3, 2);");
    assert_eq!(out, "3");
}

/// Verifies `min(5, 4, 3, 2, 1)` returns `"1"` (smallest of five integers in descending order).
#[test]
fn test_min_five_args() {
    let out = compile_and_run("<?php echo min(5, 4, 3, 2, 1);");
    assert_eq!(out, "1");
}

/// Verifies `abs()` of a boxed Mixed value (a heterogeneous-array element) applies the
/// numeric absolute value per the runtime tag instead of operating on the boxed-cell
/// pointer. Before the fix this printed garbage pointers; the int and float results must
/// both be correct and keep PHP's int→int / float→float formatting.
#[test]
fn test_abs_mixed_array_element_preserves_int_and_float() {
    let out = compile_and_run(
        r#"<?php $a = [-5, -2.5, 7, -3.25]; foreach ($a as $v) { echo abs($v), ","; }"#,
    );
    assert_eq!(out, "5,2.5,7,3.25,");
}

/// Verifies `pow()` coerces boxed Mixed operands (heterogeneous-array elements) to their
/// numeric value before exponentiating, instead of converting the boxed-cell pointer.
/// Covers a Mixed base, a Mixed exponent, and both operands Mixed.
#[test]
fn test_pow_mixed_base_and_exponent() {
    let out = compile_and_run(
        r#"<?php $a = [-5, -2.5, 4, 3]; echo pow($a[0], 2), "|", pow(2, $a[1]), "|", pow($a[2], $a[3]);"#,
    );
    assert_eq!(out, "25|0.17677669529664|64");
}

/// Verifies `is_float()` of a boxed Mixed value (a heterogeneous-array element) tests the
/// runtime tag instead of constant-folding to false. Before the fix every element of a
/// mixed int/float array reported "i"; floats must report "f" while ints/strings/bools
/// report "i", matching the sibling predicates (is_int already did this).
#[test]
fn test_is_float_mixed_array_element_tests_runtime_tag() {
    let out = compile_and_run(
        r#"<?php $a = [-5, -2.5, 7, 3.25, "x", true]; foreach ($a as $v) { echo (is_float($v) ? "f" : "i"); }"#,
    );
    assert_eq!(out, "ififii");
}

/// Verifies `is_nan`/`is_finite`/`is_infinite` of a boxed Mixed value cast the payload to a
/// double (via `__rt_mixed_cast_float`) before the IEEE check, instead of treating the cell
/// pointer as a float. Iterates a heterogeneous float/int array so the elements are Mixed.
#[test]
fn test_is_nan_finite_infinite_mixed_array_element() {
    let out = compile_and_run(
        r#"<?php $a = [NAN, 7, INF, 2.5]; foreach ($a as $v) { echo (is_nan($v)?"N":"-"), (is_finite($v)?"F":"-"), (is_infinite($v)?"I":"-"), "|"; }"#,
    );
    assert_eq!(out, "N--|-F-|--I|-F-|");
}

/// Verifies `is_infinite(NAN)` is false. On x86_64 the `ucomisd`/`sete` infinity check set
/// the zero flag for the unordered NaN comparison and wrongly reported NaN as infinite; the
/// fix adds a NaN parity guard (the NaN comparison is unordered, never equal to ±Inf).
#[test]
fn test_is_infinite_nan_is_false() {
    let out = compile_and_run(
        r#"<?php echo (is_infinite(NAN)?"1":"0"), (is_infinite(INF)?"1":"0"), (is_infinite(-INF)?"1":"0"), (is_infinite(2.5)?"1":"0");"#,
    );
    assert_eq!(out, "0110");
}

/// Verifies `is_numeric()` of a boxed Mixed value unboxes the runtime tag and, for a string
/// payload, runs the numeric-string scan — instead of constant-folding to false. Covers
/// int/float (numeric), numeric and non-numeric strings, bool, and a bare `.`.
#[test]
fn test_is_numeric_mixed_array_element() {
    let out = compile_and_run(
        r#"<?php $a = [2.5, "3.14", 5, "x", true, "-7", "."]; foreach ($a as $v) { echo (is_numeric($v) ? "1" : "0"); }"#,
    );
    assert_eq!(out, "1110010");
}

/// Regression: a user-defined function in a namespace whose name collides with a procedural
/// date/time alias (e.g. `date_diff`) must NOT be hijacked into the OOP desugaring. The name
/// resolver only rewrites the alias when no user function of that name is declared.
#[test]
fn test_namespaced_user_function_shadows_date_alias() {
    let out = compile_and_run(
        r#"<?php
namespace App;
function date_diff($a, $b) { return "user:" . ($a + $b); }
function timezone_name_get($x) { return "tz:" . $x; }
echo date_diff(1, 2), "|", timezone_name_get(5);
"#,
    );
    assert_eq!(out, "user:3|tz:5");
}

/// `is_countable()` accepts arrays and `Countable` implementations but rejects other values.
#[test]
fn test_is_countable_compatibility_helper() {
    let out = compile_and_run(
        r#"<?php
class CountedValue implements Countable {
    public function count(): int { return 1; }
}
var_dump(is_countable([]), is_countable(new CountedValue()), is_countable(new stdClass()), is_countable(1));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(false)\nbool(false)\n"
    );
}


/// `touch()` accepts a gradual timestamp, like every other builtin with a declared `int` parameter.
///
/// `time() + 100` is `PhpType::Mixed` in this checker, because PHP promotes an overflowing int
/// addition to float. Every other builtin takes that value — `date('Y', time() + 100)`,
/// `str_repeat()`, `substr()` all compile and run — because the contract's declared `int`
/// parameter drives a boundary coercion before the call. `touch()` alone refused it, from a
/// hand-written check that tested `PhpType::Int | PhpType::Void` directly and predates that path.
///
/// Symfony's `FilesystemCommonTrait::write()` writes `touch($tmp, $expiresAt ?: time() + 31556952)`,
/// which is the whole of the cache's expiry handling.
///
/// The assertion reads the mtime back rather than trusting the return value: a coercion that
/// produced the wrong integer would still return `true`.
///
/// Oracle: `php -n` prints the asserted lines.
#[test]
fn test_touch_accepts_a_gradual_timestamp() {
    let out = compile_and_run(
        r#"<?php
$dir = sys_get_temp_dir() . '/elephc-touch-gradual';
@mkdir($dir);
$f = $dir . '/f.txt';
file_put_contents($f, 'x');

function stamp(string $f, ?int $expiresAt = null): string
{
    if (null !== $expiresAt) {
        touch($f, $expiresAt ?: time() + 100);
        return 'touched';
    }
    return 'skipped';
}

echo stamp($f), "\n";
echo stamp($f, 1700000000), "\n";
clearstatcache();
echo filemtime($f), "\n";
echo stamp($f, 0), "\n";
clearstatcache();
var_dump(filemtime($f) > 1700000000);
unlink($f);
rmdir($dir);
"#,
    );
    assert_eq!(out, "skipped\ntouched\n1700000000\ntouched\nbool(true)\n");
}


/// `strncmp`/`strncasecmp` exist for INTERPRETED code, and return php's byte difference.
///
/// Both were AOT-only: the compiled backend had them, the Magician registry did not, so any
/// interpreted caller died with `call to undefined function strncmp()`. Twig's
/// `FilesystemLoader::findTemplate` calls `strncmp($name, '@', 1)` on every template lookup, and a
/// compiled Symfony app loads its templates through the interpreter, so it rendered nothing.
///
/// THE MAGNITUDE IS OBSERVABLE and a sign-only result is a different function:
/// `zend_binary_strncmp` returns `memcmp`'s value and falls back to the length difference, so php
/// prints 46 for `strncmp('ns/x', '@', 1)` (`'n'` 110 minus `'@'` 64) and -32 for `('Abc','abc',3)`.
///
/// The fixture runs each case twice — compiled, then through `eval()` — because the two
/// implementations are independent and only the second one was missing.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_strncmp_is_available_to_interpreted_code_and_matches_php() {
    let _eval = with_eval();
    let out = compile_and_run(
        r#"<?php
$cases = [['abc', 'abd', 2], ['abc', 'abd', 3], ['@ns', '@', 1], ['ns', '@', 1], ['ab', 'abc', 5], ['Abc', 'abc', 3], ['abc', 'abd', 0]];
$compiled = '';
foreach ($cases as [$a, $b, $n]) { $compiled .= strncmp($a, $b, $n) . '/' . strncasecmp($a, $b, $n) . ';'; }
echo $compiled, "\n";
eval('$r = ""; foreach ($cases as [$a, $b, $n]) { $r .= strncmp($a, $b, $n) . "/" . strncasecmp($a, $b, $n) . ";"; } echo $r, "\n";');
"#,
    );
    let expected = "0/0;-1/-1;0/0;46/46;-1/-1;-32/0;0/0;\n";
    assert_eq!(out, format!("{expected}{expected}"));
}

/// Verifies `is_callable()`'s `$syntax_only` and `&$callable_name` parameters against php 8.5.10.
///
/// The backend predicate takes the value alone and answers whether it can be CALLED.
/// `$syntax_only` asks a different question -- whether the value has callable SHAPE -- and
/// `symfony/http-kernel`'s `ServiceValueResolver` asks it (`is_callable($controller, true)`) before
/// flattening `[$class, $method]` into `Class::method`. The two-argument call used to stop the
/// whole build with "is_callable() takes exactly 1 argument".
///
/// Every line below was taken from reference php rather than reasoned about, because the rule is
/// not "skip the existence check": an array needs exactly the keys 0 and 1 with a string at 1, an
/// object still has to be invokable under `$syntax_only`, and `$callable_name` is written even
/// when the answer is false -- as the literal `Array` for an array that does not conform.
#[test]
fn test_is_callable_reports_syntax_only_shape_and_the_callable_name() {
    let out = compile_and_run(
        r#"<?php
class C { public function m() {} public static function s() {} public function __invoke() {} }
class D { public function m() {} }

function probe($value): string
{
    $strict = null;
    $syntax = null;
    $a = is_callable($value, false, $strict);
    $b = is_callable($value, true, $syntax);
    return ($a ? 'T' : 'F') . ':' . $strict . '|' . ($b ? 'T' : 'F') . ':' . $syntax;
}

$o = new C();
$d = new D();
echo probe(''), "\n";
echo probe('strlen'), "\n";
echo probe('NoSuchFn'), "\n";
echo probe('C::s'), "\n";
echo probe('C::nope'), "\n";
echo probe([$o, 'm']), "\n";
echo probe([$o, 'nope']), "\n";
echo probe(['C', 's']), "\n";
echo probe(['C', 'nope']), "\n";
echo probe(['NoCls', 'm']), "\n";
echo probe([$o]), "\n";
echo probe([$o, 'm', 'x']), "\n";
echo probe([1, 2]), "\n";
echo probe([$o, 2]), "\n";
echo probe($o), "\n";
echo probe($d), "\n";
echo probe(42), "\n";
echo probe(null), "\n";
echo probe(true), "\n";
echo probe(['a' => 1]), "\n";
echo probe(['x' => $o, 'y' => 'm']), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "F:|T:\n",
            "T:strlen|T:strlen\n",
            "F:NoSuchFn|T:NoSuchFn\n",
            "T:C::s|T:C::s\n",
            "F:C::nope|T:C::nope\n",
            "T:C::m|T:C::m\n",
            "F:C::nope|T:C::nope\n",
            "T:C::s|T:C::s\n",
            "F:C::nope|T:C::nope\n",
            "F:NoCls::m|T:NoCls::m\n",
            "F:Array|F:Array\n",
            "F:Array|F:Array\n",
            "F:Array|F:Array\n",
            "F:Array|F:Array\n",
            "T:C::__invoke|T:C::__invoke\n",
            "F:D::__invoke|F:D::__invoke\n",
            "F:42|F:42\n",
            "F:|F:\n",
            "F:1|F:1\n",
            "F:Array|F:Array\n",
            "F:Array|F:Array\n",
        )
    );
}

/// Verifies a `callable` parameter accepts every shape php's `callable` accepts, arrays included.
///
/// `[$object, 'method']` and `['Class', 'method']` are two of the three shapes a callable HAS.
/// elephc already resolved both in BUILTIN callback position, and refused them at a user-declared
/// `callable` parameter -- `symfony/http-foundation`'s `SessionFactory(…, ?callable $usageReporter)`
/// is handed exactly such a pair by the generated container, and that stopped the build.
///
/// Accepting the pair is only half of it: a `callable` parameter's storage is a DESCRIPTOR, and an
/// array is a hash pointer. Relaxing the checker alone type-checked and then faulted on the first
/// call through the parameter, so the argument binding emits `Op::NormalizeCallable` -- the same
/// conversion the callable-array path already uses.
#[test]
fn test_a_callable_parameter_accepts_an_object_method_pair() {
    let out = compile_and_run(
        r#"<?php
class Greeter
{
    public function hello(string $n): string { return "hello $n"; }
    public static function shout(string $n): string { return strtoupper($n); }
}

function apply(callable $c, string $n): string
{
    return $c($n);
}

function applyNullable(?callable $c, string $n): string
{
    return $c === null ? "none" : $c($n);
}

$g = new Greeter();
echo apply('strtoupper', 'a'), "\n";
echo apply([$g, 'hello'], 'b'), "\n";
echo apply(['Greeter', 'shout'], 'c'), "\n";
echo apply('Greeter::shout', 'd'), "\n";
echo apply(static fn (string $n): string => "fn $n", 'e'), "\n";
echo applyNullable([$g, 'hello'], 'f'), "\n";
echo applyNullable(null, 'g'), "\n";
"#,
    );
    assert_eq!(out, "A\nhello b\nC\nD\nfn e\nhello f\nnone\n");
}

/// Verifies a forwarded constructor argument that cannot bind THROWS instead of refusing the build.
///
/// php exempts constructors from inheritance signature rules, so an overriding `__construct` may
/// declare a different parameter list entirely and still forward positionally to
/// `parent::__construct`, landing arguments in differently typed slots. That is loadable php: the
/// `TypeError` arrives only if the path runs. `twig/twig`'s
/// `ExtensionSet::convertInfixExpressionParser` is the shape -- its anonymous subclass declares
/// `array $aliases` where the parent declares `?string $description` and forwards it -- and
/// refusing it at compile time refused every program that merely CONTAINS Twig.
///
/// The message matches php 8.5.10 except for php's trailing `, called in <file> on line <n>`,
/// which names the CALLER's file: the checker records the site before file attribution runs, so
/// that clause is not available to it.
#[test]
fn test_a_forwarded_constructor_argument_mismatch_throws_at_the_call() {
    let out = compile_and_run(
        r#"<?php
class Base
{
    public function __construct(
        private string $name,
        private ?string $description = null,
        private array $aliases = [],
    ) {
    }
}

class Child extends Base
{
    public function __construct(string $name, array $aliases = [])
    {
        parent::__construct($name, $aliases);
    }
}

echo "before\n";
try {
    $c = new Child('x', ['a']);
    echo "constructed\n";
} catch (\TypeError $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
echo "after\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "before\n",
            "TypeError: Base::__construct(): Argument #2 ($description) must be of type ?string, array given\n",
            "after\n",
        )
    );
}

/// `implode()` over a homogeneous float array joins each element in PHP's `precision = 14` text,
/// for indexed and associative arrays, `join()`, a long separator, runtime values, exponents and
/// infinities. The raw 8-byte doubles were read through the string-slot layout, and the call is
/// now refused at compile time instead of printing nothing. Regression for #640.
#[test]
fn test_implode_joins_a_float_array() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$r = [1.5, 2.5];
echo implode(",", $r), "\n";
echo implode(", ", [1.5, 2.5, 3.5]), "\n";
echo join([0.1, 0.2]), "\n";
$scale = $argc + 0.5;
$vals = [$scale, $scale * 3, -$scale / 7, 1e20 * $scale, 1.0e-7 * $scale, 100.0];
echo implode(" | ", $vals), "\n";
echo implode("<long separator of many bytes>", [INF, -INF, 0.0, -0.0]), "\n";
$assoc = ["a" => 1.25, "b" => 2.75];
echo implode("-", $assoc), "\n";
echo "[" . implode(",", []) . "]\n";
$f = [];
for ($i = 0; $i < 5; $i++) { $f[] = $i / 4; }
echo implode(";", $f), "\n";
$total = 0;
for ($i = 0; $i < 40; $i++) { $total += strlen(implode("/", [$i + 0.5, $i * 1.5])); }
echo $total, "\n";
echo strtoupper(implode("x", [1.5, 2.0])) . "!" . "\n";
"#,
    );
    assert_eq!(
        out.stdout,
        concat!(
            "1.5,2.5\n",
            "1.5, 2.5, 3.5\n",
            "0.10.2\n",
            "1.5 | 4.5 | -0.21428571428571 | 1.5E+20 | 1.5E-7 | 100\n",
            "INF<long separator of many bytes>-INF<long separator of many bytes>0<long separator of many bytes>-0\n",
            "1.25-2.75\n",
            "[]\n",
            "0;0.25;0.5;0.75;1\n",
            "303\n",
            "1.5X2!\n",
        ),
        "stderr: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Verifies three shapes the backend used to refuse, each of which deferred a Symfony demo
/// vendor file to the interpreter and forced a whole second compile: `unpack('H*name')`
/// (league/uri `IPv6\Converter`), an integer `substr_replace()` replacement (Symfony's
/// `HttpClientTrait`) and a runtime-name property read on a class the program never declares
/// (`SimpleXMLElement` in the validator's `XmlFileLoader`), which now fails only when it runs.
/// Expected output is php 8.5's.
#[test]
fn test_backend_refusals_that_forced_a_second_compile() {
    let out = compile_and_run(
        r#"<?php
class Meta { public $p = null; public function set($v) { $this->p = $v; } }
function load(Meta $m, \SimpleXMLElement $d): void {
    if (\count($d->{'group-sequence-provider'}) > 0) {
        $m->set($d->{'group-sequence-provider'}[0]->value ?: null);
    }
}
$hex = (array) unpack('H*hex', (string) inet_pton('2001:db8::1'));
echo implode(':', str_split(strtolower($hex['hex'] ?? ''), 4)), "\n";
var_dump(unpack('H*', "\x01\xab"));
echo substr_replace('Content-Length: 0', \strlen('abcdef'), 16), "|", substr_replace('xyz', 7, 1, 1), "\n";
if ($argc > 5) { load(new Meta(), json_decode($argv[1])); }
echo "ok\n";
"#,
    );
    assert_eq!(
        out,
        "2001:0db8:0000:0000:0000:0000:0000:0001\narray(1) {\n  [1]=>\n  string(4) \"01ab\"\n}\nContent-Length: 6|x7z\nok\n"
    );
}

