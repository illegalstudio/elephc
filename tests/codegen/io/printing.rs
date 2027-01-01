//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of I/O printing, including print basic, print integer, and print expression returns one.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies that `print` outputs a plain string literal unchanged.
#[test]
fn test_print_basic() {
    let out = compile_and_run("<?php print \"hello\";");
    assert_eq!(out, "hello");
}

/// Verifies that `print` outputs a bare integer literal as its decimal string representation.
#[test]
fn test_print_int() {
    let out = compile_and_run("<?php print 42;");
    assert_eq!(out, "42");
}

/// Verifies that `print` returns `1` when used in an expression context, matching PHP's value-for-side-effect semantics.
#[test]
fn test_print_expression_returns_one() {
    let out = compile_and_run("<?php $ok = print \"hello\"; echo \"\\n\"; echo $ok;");
    assert_eq!(out, "hello\n1");
}

/// Verifies that `print` returning `1` is correctly absorbed by `echo`, producing `"x1"` not `"x"` or a parse error.
#[test]
fn test_print_expression_can_be_nested_in_echo() {
    let out = compile_and_run("<?php echo print \"x\";");
    assert_eq!(out, "x1");
}

/// Verifies that `print` can accept a short-ternary expression as its operand; `print` binds tighter than `?:`, so `false ?: "fallback"` is evaluated first, then printed, and the resulting `1` return is echoed.
#[test]
fn test_print_expression_operand_accepts_short_ternary() {
    let out = compile_and_run("<?php echo print false ?: \"fallback\";");
    assert_eq!(out, "fallback1");
}

/// Verifies precedence: `print "x" and false` parses as `(print "x") and false` — `print` outputs and returns `1`, which is truthy, so `and false` does not suppress output.
#[test]
fn test_print_expression_binds_tighter_than_word_and() {
    let out = compile_and_run("<?php echo print \"x\" and false;");
    assert_eq!(out, "x");
}

/// Verifies that `print __FILE__` emits the source file path at compile time (magic constant lowering).
#[test]
fn test_print_expression_lowers_magic_constants() {
    let out = compile_and_run("<?php print __FILE__;");
    assert!(out.ends_with("test.php"), "unexpected __FILE__ output: {out}");
}

/// Verifies `var_dump` formats a bare integer as `int(N)` with a trailing newline.
#[test]
fn test_var_dump_int() {
    let out = compile_and_run("<?php var_dump(42);");
    assert_eq!(out, "int(42)\n");
}

/// Verifies `var_dump` formats a string as `string(N) "..."` including length, quotes, and a trailing newline.
#[test]
fn test_var_dump_string() {
    let out = compile_and_run(r#"<?php var_dump("hello");"#);
    assert_eq!(out, "string(5) \"hello\"\n");
}

/// Verifies `var_dump` formats boolean `true` as `bool(true)` with a trailing newline.
#[test]
fn test_var_dump_bool_true() {
    let out = compile_and_run("<?php var_dump(true);");
    assert_eq!(out, "bool(true)\n");
}

/// Verifies `var_dump` formats boolean `false` as `bool(false)` with a trailing newline.
#[test]
fn test_var_dump_bool_false() {
    let out = compile_and_run("<?php var_dump(false);");
    assert_eq!(out, "bool(false)\n");
}

/// Verifies `var_dump` formats `null` as `NULL` (uppercase, no parentheses) with a trailing newline.
#[test]
fn test_var_dump_null() {
    let out = compile_and_run("<?php var_dump(null);");
    assert_eq!(out, "NULL\n");
}

/// Verifies `var_dump` formats a float as `float(VALUE)` with full precision and a trailing newline.
#[test]
fn test_var_dump_float() {
    let out = compile_and_run("<?php var_dump(3.14);");
    assert_eq!(out, "float(3.14)\n");
}

/// Verifies `var_dump` emits the correct concrete type tag and value for each heterogeneous assoc-array slot: int, string, bool, null, array, and object.
#[test]
fn test_var_dump_mixed_prints_concrete_payload() {
    let out = compile_and_run(
        r#"<?php
class Box {}

$map = [
    "i" => 42,
    "s" => "hello",
    "b" => true,
    "n" => null,
    "a" => [1, 2],
    "o" => new Box(),
];

var_dump($map["i"]);
var_dump($map["s"]);
var_dump($map["b"]);
var_dump($map["n"]);
var_dump($map["a"]);
var_dump($map["o"]);
"#,
    );
    // The array slot dumps its elements: the boxed Mixed unbox lands on the real
    // array, and the universal indexed walker reads its runtime value_type stamp
    // (int) rather than assuming boxed cells. The object slot renders its full
    // body AND its `#1` PHP object handle; this whole expectation is byte-for-byte
    // `php -d xdebug.mode=off` output. See `tests/var_dump_object_tests.rs` for the
    // handle-numbering parity suite.
    assert_eq!(
        out,
        concat!(
            "int(42)\n",
            "string(5) \"hello\"\n",
            "bool(true)\n",
            "NULL\n",
            "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n",
            "object(Box)#1 (0) {\n}\n",
        )
    );
}

/// Verifies `print_r` outputs a bare integer as its decimal string representation (no type label), no trailing newline.
#[test]
fn test_print_r_int() {
    let out = compile_and_run("<?php print_r(42);");
    assert_eq!(out, "42");
}

/// Verifies `print_r` outputs a string unchanged, no type label, no trailing newline.
#[test]
fn test_print_r_string() {
    let out = compile_and_run(r#"<?php print_r("hello");"#);
    assert_eq!(out, "hello");
}

/// Verifies `print_r` outputs `1` for boolean `true`, no type label, no trailing newline.
#[test]
fn test_print_r_bool_true() {
    let out = compile_and_run("<?php print_r(true);");
    assert_eq!(out, "1");
}

/// Verifies `print_r` outputs an empty string for boolean `false`.
#[test]
fn test_print_r_bool_false() {
    let out = compile_and_run("<?php print_r(false);");
    assert_eq!(out, "");
}

/// Verifies `print_r` renders an indexed array with PHP's recursive
/// `Array\n(\n    [N] => value\n)\n` body and numeric keys.
#[test]
fn test_print_r_array() {
    let out = compile_and_run("<?php print_r([1, 2, 3]);");
    assert_eq!(out, "Array\n(\n    [0] => 1\n    [1] => 2\n    [2] => 3\n)\n");
}

/// Verifies `print_r` renders an indexed string array, with raw (unquoted) values.
#[test]
fn test_print_r_string_array() {
    let out = compile_and_run(r#"<?php print_r(["a", "b", "c"]);"#);
    assert_eq!(out, "Array\n(\n    [0] => a\n    [1] => b\n    [2] => c\n)\n");
}

/// Verifies `print_r` renders a bool array with PHP's `1`/empty rendering for true/false.
#[test]
fn test_print_r_bool_array() {
    let out = compile_and_run("<?php print_r([true, false, true]);");
    assert_eq!(out, "Array\n(\n    [0] => 1\n    [1] => \n    [2] => 1\n)\n");
}

/// Verifies `print_r` renders a float array using PHP's float text.
#[test]
fn test_print_r_float_array() {
    let out = compile_and_run("<?php print_r([1.5, 2.25]);");
    assert_eq!(out, "Array\n(\n    [0] => 1.5\n    [1] => 2.25\n)\n");
}

/// Verifies `print_r` renders an associative array with unquoted string keys.
#[test]
fn test_print_r_assoc_array() {
    let out = compile_and_run(r#"<?php print_r(["name" => "bob", "age" => 30]);"#);
    assert_eq!(out, "Array\n(\n    [name] => bob\n    [age] => 30\n)\n");
}

/// Verifies `print_r` renders an empty array as the bare `Array\n(\n)\n` shell.
#[test]
fn test_print_r_empty_array() {
    let out = compile_and_run("<?php print_r([]);");
    assert_eq!(out, "Array\n(\n)\n");
}

/// Verifies `print_r` renders a hash with a heterogeneous (Mixed) value set,
/// matching PHP's per-type rendering (string raw, bool `1`, null empty).
#[test]
fn test_print_r_mixed_value_hash() {
    let out = compile_and_run(r#"<?php print_r(["s" => "x", "b" => true, "n" => null]);"#);
    assert_eq!(out, "Array\n(\n    [s] => x\n    [b] => 1\n    [n] => \n)\n");
}

/// Verifies `print_r` recurses into a nested array inside a hash, indenting the
/// nested body by 8 spaces per level and emitting the trailing blank line that
/// PHP writes after a nested array's closing paren.
#[test]
fn test_print_r_nested_array_in_hash() {
    let out = compile_and_run(r#"<?php print_r(["x" => [1, 2], "y" => 3]);"#);
    assert_eq!(
        out,
        "Array\n(\n    [x] => Array\n        (\n            [0] => 1\n            [1] => 2\n        )\n\n    [y] => 3\n)\n"
    );
}

/// Verifies `print_r` recurses into an array of arrays (indexed nesting), which
/// relies on the runtime value_type stamp to dispatch the nested element type.
#[test]
fn test_print_r_nested_indexed_arrays() {
    let out = compile_and_run("<?php print_r([[1, 2], [3, 4]]);");
    assert_eq!(
        out,
        "Array\n(\n    [0] => Array\n        (\n            [0] => 1\n            [1] => 2\n        )\n\n    [1] => Array\n        (\n            [0] => 3\n            [1] => 4\n        )\n\n)\n"
    );
}

/// Verifies `print_r` renders a deeply nested structure with the correct
/// cumulative indentation at each level.
#[test]
fn test_print_r_deep_nesting() {
    let out = compile_and_run(r#"<?php print_r([1 => ["a" => ["z" => 9]]]);"#);
    assert_eq!(
        out,
        "Array\n(\n    [1] => Array\n        (\n            [a] => Array\n                (\n                    [z] => 9\n                )\n\n        )\n\n)\n"
    );
}

/// Verifies `print_r` renders a single boxed Mixed scalar (an element read from
/// a heterogeneous array) with no type wrapper, matching PHP.
#[test]
fn test_print_r_mixed_scalar_element() {
    let out = compile_and_run(
        r#"<?php $a = [1, "two", 3.5, true, null]; print_r($a[1]); echo "|"; print_r($a[3]);"#,
    );
    assert_eq!(out, "two|1");
}

/// Verifies `print_r($value, true)` returns the rendered int as a string instead
/// of writing to stdout.
#[test]
fn test_print_r_return_int() {
    let out = compile_and_run(r#"<?php echo print_r(42, true);"#);
    assert_eq!(out, "42");
}

/// Verifies `print_r($value, true)` returns the rendered string unchanged.
#[test]
fn test_print_r_return_string() {
    let out = compile_and_run(r#"<?php echo print_r("hello", true);"#);
    assert_eq!(out, "hello");
}

/// Verifies `print_r($value, true)` returns `1` for boolean true (no type label).
#[test]
fn test_print_r_return_bool_true() {
    let out = compile_and_run(r#"<?php echo print_r(true, true);"#);
    assert_eq!(out, "1");
}

/// Verifies `print_r($value, true)` returns the empty string for boolean false.
#[test]
fn test_print_r_return_bool_false() {
    let out = compile_and_run(r#"<?php $s = print_r(false, true); echo strlen($s);"#);
    assert_eq!(out, "0");
}

/// Verifies `print_r($value, true)` returns the full array body as a string.
#[test]
fn test_print_r_return_array() {
    let out = compile_and_run(r#"<?php echo print_r([1, 2, 3], true);"#);
    assert_eq!(out, "Array\n(\n    [0] => 1\n    [1] => 2\n    [2] => 3\n)\n");
}

/// Verifies `print_r($value, true)` returns the associative-array body as a string.
#[test]
fn test_print_r_return_assoc_array() {
    let out = compile_and_run(r#"<?php echo print_r(["a" => 1], true);"#);
    assert_eq!(out, "Array\n(\n    [a] => 1\n)\n");
}

/// Verifies `print_r($value, true)` captures nested array output recursively.
#[test]
fn test_print_r_return_nested_array() {
    let out = compile_and_run(r#"<?php echo print_r([[1, 2], [3, 4]], true);"#);
    assert_eq!(
        out,
        "Array\n(\n    [0] => Array\n        (\n            [0] => 1\n            [1] => 2\n        )\n\n    [1] => Array\n        (\n            [0] => 3\n            [1] => 4\n        )\n\n)\n"
    );
}

/// Verifies `print_r($value)` without `$return` still writes to stdout (backward compat).
#[test]
fn test_print_r_no_return_still_echoes() {
    let out = compile_and_run(r#"<?php $r = print_r(42); echo "|$r";"#);
    assert_eq!(out, "42|1");
}

/// Verifies `print_r($value, false)` keeps echo mode (writes to stdout, returns true).
#[test]
fn test_print_r_return_false_echoes() {
    let out = compile_and_run(r#"<?php $r = print_r(42, false); echo "|$r";"#);
    assert_eq!(out, "42|1");
}

/// Verifies the string returned by `print_r($value, true)` has the correct length.
#[test]
fn test_print_r_return_length() {
    let out = compile_and_run(r#"<?php echo strlen(print_r(["a" => 1], true));"#);
    assert_eq!(out, "23");
}

/// Verifies `print_r($value, $flag)` with a runtime-truthy flag selects return
/// mode at runtime: nothing is echoed by print_r and the rendered string is
/// returned (as a boxed Mixed value, since the static type is `string|bool`).
#[test]
fn test_print_r_return_runtime_flag_true() {
    let out = compile_and_run(
        r#"<?php
$flag = $argc > 0;
$r = print_r("hi", $flag);
echo "|";
echo $r;
"#,
    );
    assert_eq!(out, "|hi");
}

/// Verifies `print_r($value, $flag)` with a runtime-falsy flag keeps echo mode:
/// the value is printed and the call returns boolean true.
#[test]
fn test_print_r_return_runtime_flag_false() {
    let out = compile_and_run(
        r#"<?php
$flag = $argc > 5;
$r = print_r("hi", $flag);
echo "|";
var_dump($r);
"#,
    );
    assert_eq!(out, "hi|bool(true)\n");
}

/// Verifies the runtime-flag return mode captures a full array body through the
/// recursive walker writes, exactly like the literal `true` fast path.
#[test]
fn test_print_r_return_runtime_flag_array() {
    let out = compile_and_run(
        r#"<?php
$flag = $argc > 0;
echo print_r([1, 2], $flag);
"#,
    );
    assert_eq!(out, "Array\n(\n    [0] => 1\n    [1] => 2\n)\n");
}

/// Verifies `print_r($value, true)` returns the whole text when it outgrows the 64 KiB static
/// capture buffer: the capture moves to a growing heap block, so all 70000 bytes come back intact.
#[test]
fn test_print_r_return_grows_beyond_initial_buffer_capacity() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("x", 70000);
$r = print_r($s, true);
echo strlen($r);
echo "|";
echo substr($r, 0, 3);
echo "|";
echo substr($r, 65533, 3);
echo "|";
echo substr($r, -3);
"#,
    );
    assert_eq!(out, "70000|xxx|xxx|xxx");
}

/// Verifies `var_dump` formats each argument independently with correct type tags and a trailing newline per call, in source order.
#[test]
fn test_var_dump_multiple() {
    let out = compile_and_run(
        r#"<?php
var_dump(1);
var_dump("hi");
var_dump(true);
"#,
    );
    assert_eq!(out, "int(1)\nstring(2) \"hi\"\nbool(true)\n");
}

/// Regression: `var_dump` of a heterogeneous (Mixed) indexed array must emit one typed line per
/// element, not an empty body. The Mixed-array walker previously masked the value_type stamp with
/// `0xff`, leaving the COW bit set so the `== Mixed` check failed and skipped the whole body.
#[test]
fn test_var_dump_mixed_indexed_array() {
    let out = compile_and_run(
        r#"<?php
var_dump([1, "x", 2.5]);
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  int(1)\n  [1]=>\n  string(1) \"x\"\n  [2]=>\n  float(2.5)\n}\n"
    );
}

/// `var_export` renders scalars the way PHP does: bare integers, `'…'`-quoted strings with
/// `\\`/`\'` escaping, `true`/`false`, `NULL`, and an integer-valued float gaining a `.0`.
#[test]
fn test_var_export_scalars() {
    let out = compile_and_run(
        r#"<?php
var_export(42); echo "|";
var_export(-5); echo "|";
var_export(3.5); echo "|";
var_export(1.0); echo "|";
var_export(true); echo "|";
var_export(false); echo "|";
var_export(null); echo "|";
var_export("it's a \\test");
"#,
    );
    assert_eq!(out, r"42|-5|3.5|1.0|true|false|NULL|'it\'s a \\test'");
}

/// `var_export(PHP_INT_MIN)` prints `-9223372036854775807-1`, as PHP does, because the plain
/// literal `-9223372036854775808` would parse back as a float. The form is used for a direct
/// argument, an array element, the `$return` mode and a runtime value; `-PHP_INT_MAX` stays plain.
#[test]
fn test_var_export_php_int_min() {
    let out = compile_and_run(
        r#"<?php
var_export(PHP_INT_MIN); echo "|";
$n = PHP_INT_MIN;
echo var_export($n, true), "|";
var_export(-PHP_INT_MAX); echo "|";
var_export([PHP_INT_MIN]);
"#,
    );
    assert_eq!(
        out,
        "-9223372036854775807-1|-9223372036854775807-1|-9223372036854775807|array (\n  0 => -9223372036854775807-1,\n)"
    );
}

/// `var_export` renders floats with PHP's `serialize_precision = -1` semantics: the
/// shortest decimal that round-trips (so `1/3` keeps 16 significant digits, not 14),
/// scientific notation with a `.0` mantissa and minimal exponent (`1.0E+17`, `1.0E-6`),
/// and `-0.0` preserved. This is distinct from the default `(string)`/`echo` precision.
#[test]
fn test_var_export_float_precision() {
    let out = compile_and_run(
        r#"<?php
var_export(0.1); echo "|";
var_export(1.0 / 3.0); echo "|";
var_export(1.5e300); echo "|";
var_export(1e17); echo "|";
var_export(1e16); echo "|";
var_export(0.000001); echo "|";
var_export(1234567890123456.0); echo "|";
var_export(-0.0); echo "|";
var_export(-123.456);
"#,
    );
    assert_eq!(
        out,
        "0.1|0.3333333333333333|1.5E+300|1.0E+17|10000000000000000.0|1.0E-6|1234567890123456.0|-0.0|-123.456"
    );
}

/// `var_export` renders arrays in PHP's parsable `array ( … )` layout: 2-space-per-level indent,
/// `key => value,` entries, integer keys bare and string keys quoted, and a nested array placed on
/// its own line. Covers the empty array and a nested associative array.
#[test]
fn test_var_export_arrays() {
    let out = compile_and_run(
        "<?php var_export([]); echo \"\\n---\\n\"; \
         var_export([1, 'two', ['a' => 1, 'b' => [10, 20]]]);",
    );
    assert_eq!(
        out,
        "array (\n)\n---\narray (\n  0 => 1,\n  1 => 'two',\n  2 => \n  array (\n    'a' => 1,\n    'b' => \n    array (\n      0 => 10,\n      1 => 20,\n    ),\n  ),\n)"
    );
}

/// `var_export($value, true)` returns the rendered string instead of printing it, and
/// `function_exists('var_export')` sees the injected function. The unused-on-echo return is null.
#[test]
fn test_var_export_return_mode_and_function_exists() {
    let out = compile_and_run(
        r#"<?php
echo function_exists("var_export") ? "Y" : "N";
echo "|";
$s = var_export([1, 2], true);
echo $s;
"#,
    );
    assert_eq!(out, "Y|array (\n  0 => 1,\n  1 => 2,\n)");
}

/// A user-defined `var_export` wins over the injected prelude (the prelude must detect the
/// declaration and skip injection, so there is no redeclaration error).
#[test]
fn test_var_export_user_definition_wins() {
    let out = compile_and_run(
        r#"<?php
function var_export($value, $return = false) { return "custom"; }
echo var_export(123, true);
"#,
    );
    assert_eq!(out, "custom");
}

// --- File I/O: CSV, timestamps, directory listing, temp files, seek/rewind/eof ---

// --- Issue #647: print_r() of a value carrying the null-container sentinel ---

/// Regression for issue #647: the exact repro. `$a[7]` misses, so the Array-typed local
/// `$arr` carries the in-band null-container sentinel. `print_r($arr)` must print NOTHING
/// and keep running — PHP's `print_r(null)` is empty output, unlike `var_dump(null)`.
#[test]
fn test_print_r_missed_indexed_read_prints_nothing() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
print_r($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #647: the same miss taken from a hash source whose value type is
/// an indexed array reaches the identical `__rt_print_r_indexed` branch.
#[test]
fn test_print_r_missed_hash_read_of_array_value_prints_nothing() {
    let out = compile_and_run_capture(
        r#"<?php
$a = ['k' => ['x', 'y']];
$arr = $a['zz'];
print_r($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert!(out.stderr.contains(r#"Warning: Undefined array key "zz""#));
}

/// Regression for issue #647: a hash source whose value type is itself a hash routes to
/// `__rt_print_r_hash`, the other walker reached through the same unguarded lowering.
#[test]
fn test_print_r_missed_hash_read_of_hash_value_prints_nothing() {
    let out = compile_and_run_capture(
        r#"<?php
$a = ['k' => ['x' => 1]];
$arr = $a['zz'];
print_r($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert!(out.stderr.contains(r#"Warning: Undefined array key "zz""#));
}

/// Regression for issue #647's post-`main` integration: object rendering was added after
/// the original fix, and a missed object read carried the same sentinel into its walker.
#[test]
fn test_print_r_missed_object_read_prints_nothing() {
    let out = compile_and_run_capture(
        r#"<?php
class PrintRNullSentinelObject {
    public int $n = 1;
}
$a = [new PrintRNullSentinelObject()];
$value = $a[7];
print_r($value);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Verifies return mode leaves its capture buffer empty when an object-typed missed read
/// resolves to PHP null, rather than passing the sentinel to the object walker.
#[test]
fn test_print_r_missed_object_read_return_mode_yields_empty_string() {
    let out = compile_and_run_capture(
        r#"<?php
class PrintRNullSentinelReturnObject {
    public int $n = 1;
}
$a = [new PrintRNullSentinelReturnObject()];
$value = $a[7];
$s = print_r($value, true);
echo "[", $s, "] len=", strlen($s), "\n";
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "[] len=0\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #647: a miss forwarded through `?? null` keeps the sentinel payload
/// while suppressing the warning; the render must still be silent rather than crash.
#[test]
fn test_print_r_missed_read_through_coalesce_null_prints_nothing() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7] ?? null;
print_r($arr);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "done\n");
    assert_eq!(out.stderr, "");
}

/// Regression for issue #647: the return mode renders into the capture buffer instead of
/// stdout, so the guard has to leave that buffer empty — PHP's `print_r(null, true)` is `""`.
#[test]
fn test_print_r_missed_read_return_mode_yields_empty_string() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
$s = print_r($arr, true);
echo "[", $s, "] len=", strlen($s), "\n";
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "[] len=0\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Regression for issue #647: the runtime-flag mode picks echo or return at run time from
/// the same rendering; a false flag must render nothing and still return PHP's `true`.
#[test]
fn test_print_r_missed_read_runtime_flag_mode_prints_nothing() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
$flag = $argc > 99;
$r = print_r($arr, $flag);
echo "[", $r, "]\n";
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "[1]\ndone\n");
    assert!(out.stderr.contains("Warning: Undefined array key 7"));
}

/// Guard for issue #647: a genuine null local and present indexed/associative arrays keep
/// their existing renderings, so the added guard does not silence live containers.
#[test]
fn test_print_r_null_local_and_present_arrays_are_unchanged() {
    let out = compile_and_run_capture(
        r#"<?php
$n = null;
print_r($n);
$a = [['x', 'y']];
print_r($a[0]);
$h = ['k' => 'v'];
print_r($h);
echo "done\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "Array\n(\n    [0] => x\n    [1] => y\n)\nArray\n(\n    [k] => v\n)\ndone\n"
    );
    assert_eq!(out.stderr, "");
}

/// Regression for issue #647: the null-container sentinel must be recognized before the
/// `Array` header write and the walker call, on every supported target. The lowering had no
/// null branch at all, so the assertion is on ordering: the sentinel comparison has to
/// precede the walker call inside the guarded body. Run under `ELEPHC_TEST_TARGET` to cover
/// the non-host architectures.
#[test]
fn test_print_r_array_emits_null_container_guard_before_walker_call() {
    let dir = make_cli_test_dir("elephc_print_r_null_container_guard");
    let (user_asm, _runtime_asm, _libs) = compile_source_to_asm_with_options(
        r#"<?php
$a = [['x', 'y']];
$arr = $a[7];
print_r($arr);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    // The zero check branches to the skip label first, so the label's first mention opens
    // the guarded body and its definition closes it; the header write and walk sit between.
    let body_start = user_asm
        .find("print_r_skip_null_array")
        .expect("missing print_r null-container skip branch");
    let body_end = user_asm
        .match_indices("print_r_skip_null_array")
        .map(|(pos, _)| pos)
        .find(|pos| user_asm[*pos..].lines().next().is_some_and(|l| l.ends_with(':')))
        .expect("missing print_r null-container skip label definition");
    let body = &user_asm[body_start..body_end];

    let (sentinel_cmp, walker_call) = match target().arch {
        Arch::AArch64 => ("cmp x0, x10", "bl __rt_print_r_indexed"),
        Arch::X86_64 => ("cmp rax, r10", "call __rt_print_r_indexed"),
    };
    let cmp_pos = body
        .find(sentinel_cmp)
        .unwrap_or_else(|| panic!("missing sentinel comparison `{sentinel_cmp}` in:\n{body}"));
    let call_pos = body
        .find(walker_call)
        .unwrap_or_else(|| panic!("missing walker call `{walker_call}` in:\n{body}"));
    assert!(
        cmp_pos < call_pos,
        "sentinel comparison must precede the print_r walker call, got:\n{body}"
    );
}

/// Verifies the object path added by the merged `main` also branches around its runtime
/// walker for both null-container representations on every supported architecture.
#[test]
fn test_print_r_object_emits_null_container_guard_before_walker_call() {
    let dir = make_cli_test_dir("elephc_print_r_null_object_guard");
    let (user_asm, _runtime_asm, _libs) = compile_source_to_asm_with_options(
        r#"<?php
class PrintRGuardObject {}
$a = [new PrintRGuardObject()];
$value = $a[7];
print_r($value);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );

    let body_start = user_asm
        .find("print_r_skip_null_object")
        .expect("missing print_r null-object skip branch");
    let body_end = user_asm
        .match_indices("print_r_skip_null_object")
        .map(|(pos, _)| pos)
        .find(|pos| user_asm[*pos..].lines().next().is_some_and(|l| l.ends_with(':')))
        .expect("missing print_r null-object skip label definition");
    let body = &user_asm[body_start..body_end];

    let (sentinel_cmp, walker_call) = match target().arch {
        Arch::AArch64 => ("cmp x0, x10", "bl __rt_print_r_object"),
        Arch::X86_64 => ("cmp rax, r10", "call __rt_print_r_object"),
    };
    let cmp_pos = body
        .find(sentinel_cmp)
        .unwrap_or_else(|| panic!("missing sentinel comparison `{sentinel_cmp}` in:\n{body}"));
    let call_pos = body
        .find(walker_call)
        .unwrap_or_else(|| panic!("missing object walker call `{walker_call}` in:\n{body}"));
    assert!(
        cmp_pos < call_pos,
        "sentinel comparison must precede the print_r object walker call, got:\n{body}"
    );
}

/// Verifies `var_dump()` renders `DateTime` through PHP's `date`/`timezone_type`/`timezone`
/// projection instead of leaking the compiler's private backing slots.
#[test]
fn test_var_dump_datetime_projects_php_debug_fields() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("UTC");
var_dump(new DateTime("2024-01-02 03:04:05.123456"));
"#,
    );
    assert_eq!(
        out,
        "object(DateTime)#1 (3) {\n  [\"date\"]=>\n  string(26) \"2024-01-02 03:04:05.123456\"\n  [\"timezone_type\"]=>\n  int(3)\n  [\"timezone\"]=>\n  string(3) \"UTC\"\n}\n"
    );
}

/// Verifies a bare `@<timestamp>` keeps PHP's fixed `+00:00` zone in the debug projection and
/// reports `timezone_type` 1 there.
#[test]
fn test_var_dump_datetime_at_timestamp_projects_fixed_offset() {
    let out = compile_and_run(
        r#"<?php
var_dump(new DateTimeImmutable("@0"));
"#,
    );
    assert_eq!(
        out,
        "object(DateTimeImmutable)#1 (3) {\n  [\"date\"]=>\n  string(26) \"1970-01-01 00:00:00.000000\"\n  [\"timezone_type\"]=>\n  int(1)\n  [\"timezone\"]=>\n  string(6) \"+00:00\"\n}\n"
    );
}

/// Verifies a DateTime subclass keeps its own public property ahead of the three debug fields,
/// matching PHP's `__debugInfo()` ordering and count.
#[test]
fn test_var_dump_datetime_subclass_keeps_user_properties() {
    let out = compile_and_run(
        r#"<?php
class MyDateTime extends DateTime { public $foo = 7; }
date_default_timezone_set("Europe/Paris");
var_dump(new MyDateTime("2024-01-02 03:04:05"));
"#,
    );
    assert_eq!(
        out,
        "object(MyDateTime)#1 (4) {\n  [\"foo\"]=>\n  int(7)\n  [\"date\"]=>\n  string(26) \"2024-01-02 03:04:05.000000\"\n  [\"timezone_type\"]=>\n  int(3)\n  [\"timezone\"]=>\n  string(12) \"Europe/Paris\"\n}\n"
    );
}

/// Verifies `print_r()` uses the same DateTime projection rather than the declared backing
/// slots.
#[test]
fn test_print_r_datetime_projects_php_debug_fields() {
    let out = compile_and_run(
        r#"<?php
date_default_timezone_set("Europe/Paris");
print_r(new DateTime("2024-01-02 03:04:05"));
"#,
    );
    assert_eq!(
        out,
        "DateTime Object\n(\n    [date] => 2024-01-02 03:04:05.000000\n    [timezone_type] => 3\n    [timezone] => Europe/Paris\n)\n"
    );
}

/// Verifies `var_export()` exports a DateTime through the virtual date fields while a user
/// class's own `__debugInfo()` still does not affect its declared-property export.
#[test]
fn test_var_export_datetime_projects_php_debug_fields() {
    let out = compile_and_run(
        r#"<?php
class MyDateTime extends DateTime { public $foo = 7; }
class DebugOnly { public $x = 1; public function __debugInfo() { return ["y" => 2]; } }
date_default_timezone_set("UTC");
var_export(new MyDateTime("2024-01-02 03:04:05"));
echo "\n";
var_export(new DebugOnly());
"#,
    );
    assert_eq!(
        out,
        "\\MyDateTime::__set_state(array(\n   'foo' => 7,\n   'date' => '2024-01-02 03:04:05.000000',\n   'timezone_type' => 3,\n   'timezone' => 'UTC',\n))\n\\DebugOnly::__set_state(array(\n   'x' => 1,\n))"
    );
}

/// Verifies `var_dump()` prints `NULL` for a declared untyped property that holds `null`, whose
/// slot keeps the in-band null sentinel the walker used to dereference as a cell (#2798).
#[test]
fn test_var_dump_declared_untyped_null_property() {
    let out = compile_and_run(
        r#"<?php
class A { public $d; public $e = null; public $f = 1; }
var_dump(new A);
echo "ok\n";
"#,
    );
    assert_eq!(
        out,
        "object(A)#1 (3) {\n  [\"d\"]=>\n  NULL\n  [\"e\"]=>\n  NULL\n  [\"f\"]=>\n  int(1)\n}\nok\n"
    );
}

/// Verifies that `var_export()` reports an object that contains itself and writes NULL there.
#[test]
fn test_var_export_self_containing_object() {
    let out = compile_and_run(
        r#"<?php
$o = new stdClass;
$o->a = 1;
$o->self = $o;
ob_start();
var_export($o);
$text = ob_get_clean();
echo str_contains($text, "var_export does not handle circular references") ? "warned\n" : "silent\n";
echo substr($text, strpos($text, "(object)"));
"#,
    );
    assert_eq!(out, "warned\n(object) array(\n   'a' => 1,\n   'self' => NULL,\n)");
}

/// The circular-reference report is an `E_WARNING`, and a handler that throws from it leaves no
/// object marked as still being exported.
#[test]
fn test_var_export_circular_warning_category_and_throwing_handler() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message) { echo "[$level] $message\n"; return true; }, E_WARNING);
$o = new stdClass; $o->self = $o;
var_export($o); echo "\n";
restore_error_handler();
set_error_handler(function (int $level, string $message) { throw new Exception($message); });
$p = new stdClass; $p->a = 1; $p->self = $p;
try { var_export($p, true); } catch (Exception $e) { echo "caught\n"; }
unset($p->self);
var_export($p);
"#,
    );
    assert_eq!(
        out,
        "[2] var_export does not handle circular references\n(object) array(\n   'self' => NULL,\n)\ncaught\n(object) array(\n   'a' => 1,\n)"
    );
}
