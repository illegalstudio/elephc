//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of casts, constants, and introspection casts, including cast integer from float, cast integer from string, and cast integer from boolean.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Compiles `<?php echo (int)3.7;` and asserts stdout is `"3"` — truncates float toward zero.
#[test]
fn test_cast_int_from_float() {
    let out = compile_and_run("<?php echo (int)3.7;");
    assert_eq!(out, "3");
}

/// Compiles `<?php echo (int)"42";` and asserts stdout is `"42"` — parses decimal integer from string.
#[test]
fn test_cast_int_from_string() {
    let out = compile_and_run("<?php echo (int)\"42\";");
    assert_eq!(out, "42");
}

/// Verifies PHP numeric-string rules for int casts, `intval()`, and Mixed string payloads.
#[test]
fn test_cast_int_from_numeric_strings_uses_php_conversion_rules() {
    let out = compile_and_run(
        r#"<?php
echo (int)" 42", ":", (float)" 42", "\n";
echo (int)"1e2", ":", (float)"1e2", "\n";
echo (int)"  +7", ":", (float)"  +7", "\n";
echo (int)"1.9", ":", (float)"1.9", "\n";
echo (int)"1.9e2", ":", (float)"1.9e2", "\n";
echo (int)"1e2abc", ":", (float)"1e2abc", "\n";
echo (int)"  -2.7e1", ":", (float)"  -2.7e1", "\n";
echo "intval:", intval("  +7"), ":", intval("1e2"), "\n";
$map = ["exp" => "1e2", "plus" => "  +7", "n" => 5];
echo "mixed:", (int)$map["exp"], ":", (int)$map["plus"];
"#,
    );
    assert_eq!(
        out,
        "42:42\n100:100\n7:7\n1:1.9\n190:190\n100:100\n-27:-27\nintval:7:100\nmixed:100:7"
    );
}

/// Regression: a cast binds tighter than the following binary operator (PHP precedence).
/// `(int)$x + 3` is `((int)$x) + 3` (not `(int)($x + 3)`), `(int)$x * 2` likewise, and
/// `(int)$n . "x"` concatenates the cast result. Before the parser fix the cast operand was
/// parsed at too-low a binding power and swallowed the trailing operator: arithmetic forms were
/// rejected as "non-numeric operands" and the concat form silently dropped the suffix.
#[test]
fn test_cast_precedence_binds_tighter_than_binary_ops() {
    let out = compile_and_run(
        r#"<?php
$x = "5";
$n = 5;
echo (int)$x + 3, "|", (int)$x * 2, "|", (float)"2.5" + 1, "|", (int)$n . "x";
"#,
    );
    assert_eq!(out, "8|10|3.5|5x");
}

/// Compiles `<?php echo (int)true;` and asserts stdout is `"1"` — true becomes 1.
#[test]
fn test_cast_int_from_bool() {
    let out = compile_and_run("<?php echo (int)true;");
    assert_eq!(out, "1");
}

/// Casting an object to int yields its object handle, the same small dense id
/// `spl_object_id()` returns. A fresh object is `1`, the next is `2`, and the id is reused
/// PHP warns and answers 1 for EVERY ordinary object, including enums; the dense object
/// handle is what `spl_object_id()` returns, not the cast. The display copy of the warning
/// goes to stdout like php CLI's `display_errors=1`.
#[test]
fn test_cast_int_from_object_warns_and_answers_one() {
    let out = compile_and_run_capture(
        r#"<?php
class Widget {}
$a = new Widget();
echo (int) $a, ":";
$b = new Widget();
echo (int) $b, ":";
echo spl_object_id($b), ":";
unset($b);
$c = new Widget();
echo (int) $c;
"#,
    );
    // The display copy of each warning is split back onto stderr by the test harness, the
    // way the phpt suite does it; the VALUES are what php prints.
    assert_eq!(out.stdout, "1:1:2:1");
    assert_eq!(
        out.stderr
            .matches("Warning: Object of class Widget could not be converted to int")
            .count(),
        3,
        "each object cast must warn once: {}",
        out.stderr
    );
}

/// Verifies a concrete object cast follows PHP's fallback result of integer `1`; the runtime also
/// emits the corresponding conversion warning on stderr.
#[test]
fn test_cast_int_from_object_returns_one() {
    let out = compile_and_run(
        r#"<?php
class IntegerCastObject {}
echo (int) new IntegerCastObject();
"#,
    );
    assert_eq!(out, "1");
}

/// Compiles `<?php echo (float)42;` and asserts stdout is `"42"` — int widens to float without truncation.
#[test]
fn test_cast_float_from_int() {
    let out = compile_and_run("<?php echo (float)42;");
    assert_eq!(out, "42");
}

/// Compiles `<?php echo (float)'3.14';` and asserts stdout is `"3.14"` — parses float from numeric string.
#[test]
fn test_cast_float_from_string() {
    let out = compile_and_run("<?php echo (float)'3.14';");
    assert_eq!(out, "3.14");
}

/// Compiles `<?php echo (float)'42';` and asserts stdout is `"42"` — string integer widens to float.
#[test]
fn test_cast_float_from_string_integer() {
    let out = compile_and_run("<?php echo (float)'42';");
    assert_eq!(out, "42");
}

/// Compiles `<?php echo (float)'abc';` and asserts stdout is `"0"` — non-numeric string becomes 0.
#[test]
fn test_cast_float_from_string_non_numeric() {
    let out = compile_and_run("<?php echo (float)'abc';");
    assert_eq!(out, "0");
}

/// Compiles `<?php echo (string)42;` and asserts stdout is `"42"`.
#[test]
fn test_cast_string_from_int() {
    let out = compile_and_run("<?php echo (string)42;");
    assert_eq!(out, "42");
}

/// Compiles `<?php echo (string)3.14;` and asserts stdout is `"3.14"`.
#[test]
fn test_cast_string_from_float() {
    let out = compile_and_run("<?php echo (string)3.14;");
    assert_eq!(out, "3.14");
}

/// Compiles `<?php echo (string)true;` and asserts stdout is `"1"`.
#[test]
fn test_cast_string_from_bool_true() {
    let out = compile_and_run("<?php echo (string)true;");
    assert_eq!(out, "1");
}

/// Compiles `<?php echo (string)false;` and asserts stdout is `""` — false becomes empty string.
#[test]
fn test_cast_string_from_bool_false() {
    let out = compile_and_run("<?php echo (string)false;");
    assert_eq!(out, "");
}

/// Compiles `<?php echo (bool)0;` and asserts stdout is `""` — zero is falsy.
#[test]
fn test_cast_bool_from_int_zero() {
    let out = compile_and_run("<?php echo (bool)0;");
    assert_eq!(out, "");
}

/// Compiles `<?php echo (bool)42;` and asserts stdout is `"1"` — non-zero int is truthy.
#[test]
fn test_cast_bool_from_int_nonzero() {
    let out = compile_and_run("<?php echo (bool)42;");
    assert_eq!(out, "1");
}

/// Compiles `<?php echo (bool)"";` and asserts stdout is `""` — empty string is falsy.
#[test]
fn test_cast_bool_from_string_empty() {
    let out = compile_and_run("<?php echo (bool)\"\";");
    assert_eq!(out, "");
}

/// Compiles `<?php echo (bool)"hello";` and asserts stdout is `"1"` — non-empty string is truthy.
#[test]
fn test_cast_bool_from_string_nonempty() {
    let out = compile_and_run("<?php echo (bool)\"hello\";");
    assert_eq!(out, "1");
}

/// Verifies casts unbox PhpMixed payload correctly: float→int truncation, string→int parse,
/// int→bool truthiness, true→string "1", null→string "", and int→string decimal.
#[test]
fn test_cast_mixed_unboxes_payload() {
    let out = compile_and_run(
        r#"<?php
$map = [
    "int" => 42,
    "float" => 3.75,
    "true" => true,
    "false" => false,
    "null" => null,
    "text" => "27",
];
echo (int)$map["float"];
echo "|";
echo (int)$map["text"];
echo "|";
echo (bool)$map["int"] ? "1" : "0";
echo (bool)$map["false"] ? "1" : "0";
echo "|";
echo (string)$map["true"];
echo "|";
echo (string)$map["null"];
echo "|";
echo (string)$map["int"];
"#,
    );
    assert_eq!(out, "3|27|10|1||42");
}

/// Verifies `(array)` casts from runtime `mixed` values link their fatal diagnostic data and
/// preserve PHP's null, scalar, and indexed-array conversion shapes.
#[test]
fn test_array_cast_from_runtime_mixed_values() {
    let out = compile_and_run(
        r#"<?php
function dump_array_cast(mixed $value): void {
    $array = (array) $value;
    echo count($array), ":";
    foreach ($array as $item) {
        echo $item, ",";
    }
    echo "|";
}
dump_array_cast(null);
dump_array_cast(42);
dump_array_cast("value");
dump_array_cast([1, 2]);
"#,
    );
    assert_eq!(out, "0:|1:42,|1:value,|2:1,2,|");
}

/// Verifies object casts preserve declared visibility keys, values, and dynamic properties.
#[test]
fn test_array_cast_from_object_preserves_php_property_shape() {
    let out = compile_and_run(
        r#"<?php
class ParentCastShape {
    private int $hidden = 1;
    protected string $guarded = 'two';
}

class ChildCastShape extends ParentCastShape {
    public bool $shown = true;
    public int $missing;
}

$declared = (array) new ChildCastShape();
$nul = chr(0);
echo $declared[$nul . 'ParentCastShape' . $nul . 'hidden'], ':';
echo $declared[$nul . '*' . $nul . 'guarded'], ':';
echo $declared['shown'] ? 'yes' : 'no', ':', count($declared), '|';

$source = ['name' => 'Ada', 'count' => 2];
$dynamic = (array) ((object) $source);
echo $dynamic['name'], ':', $dynamic['count'], '|';

function exported_object_shape(object $value): array {
    $data = [];
    foreach ((array) $value as $key => $item) {
        $data[$key] = $item;
    }
    return $data;
}

$typed = exported_object_shape((object) ['typed' => 'ok']);
echo $typed['typed'];
"#,
    );
    assert_eq!(out, "1:two:yes:3|Ada:2|ok");
}

/// Verifies that `(object)` creates an isolated stdClass view of associative-array entries.
#[test]
fn test_object_cast_from_assoc_array_isolated_from_source() {
    let out = compile_and_run(
        r#"<?php
$source = ["name" => "array", "count" => 2];
$object = (object) $source;
$object->name = "object";
echo get_class($object), "|", $source["name"], "|", $object->name, "|", $object->count;
"#,
    );
    assert_eq!(out, "stdClass|array|object|2");
}

/// Compiles `<?php echo (integer)3.7;` and asserts stdout is `"3"` — (integer) is a PHP alias for (int).
#[test]
fn test_cast_integer_alias() {
    let out = compile_and_run("<?php echo (integer)3.7;");
    assert_eq!(out, "3");
}

/// Compiles `<?php echo (double)42;` and asserts stdout is `"42"` — (double) is a PHP alias for (float).
#[test]
fn test_cast_double_alias() {
    let out = compile_and_run("<?php echo (double)42;");
    assert_eq!(out, "42");
}

/// Compiles `<?php echo (boolean)1;` and asserts stdout is `"1"` — (boolean) is a PHP alias for (bool).
#[test]
fn test_cast_boolean_alias() {
    let out = compile_and_run("<?php echo (boolean)1;");
    assert_eq!(out, "1");
}

/// Verifies cast keywords are case-insensitive: INTEGER, DOUBLE, STRING, BOOLEAN all work.
#[test]
fn test_cast_keywords_are_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
echo (INTEGER)3.7;
echo ":";
echo (DOUBLE)"2.5";
echo ":";
echo (STRING)42;
echo ":";
echo (BOOLEAN)0 ? "true" : "false";
"#,
    );
    assert_eq!(out, "3:2.5:42:false");
}

// --- gettype ---

// --- PHP float->int cast edge cases ---

/// Verifies `(int)` and `intval()` on NaN/±INF return `0` like PHP, on both supported targets.
///
/// AArch64 `fcvtzs` saturates and x86_64 `cvttsd2si` returns `INT64_MIN`, so both targets used
/// to disagree with PHP and with each other. Values go through `$argc` so the folders cannot
/// evaluate the cast at compile time.
#[test]
fn test_cast_int_from_nan_and_infinity_is_zero() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
echo (int)(NAN * $n), ':', (int)(INF * $n), ':', (int)(-INF * $n);
echo ':', intval(NAN * $n), ':', intval(INF * $n);
"#,
    );
    assert_eq!(out, "0:0:0:0:0");
}

/// Verifies `(int)` of a float far outside the int64 range matches PHP's modulo-2^64 result.
#[test]
fn test_cast_int_from_out_of_range_float() {
    let out = compile_and_run(
        r#"<?php
$n = $argc;
echo (int)(1e300 * $n), ':', (int)(-1e300 * $n), ':', (int)(1.5e19 * $n);
"#,
    );
    assert_eq!(out, "0:0:-3446744073709551616");
}

/// Verifies RUNTIME `(float)` / `(int)` string casts follow PHP's numeric-string grammar
/// rather than libc `strtod`'s, so they agree with the compile-time folder in
/// `crate::optimize::fold::casts`. PHP has no `INF`/`NAN` spelling (`(float)"INF"` is
/// `0.0`), no hexadecimal form (`(int)"0x1A"` is `0`, not `26`) and no underscore
/// separator (`(float)"1_000"` is `1.0`); leading/trailing whitespace is allowed, a bare
/// `"1e"` stops before the exponent, and only the leading numeric run counts.
/// The strings come out of a `foreach`, so the runtime helpers are what is exercised.
#[test]
fn test_runtime_string_casts_follow_php_numeric_string_grammar() {
    let out = compile_and_run(
        r#"<?php
$strings = ["INF", "-INF", "nan", "infinity", "0x1A", "1e400", " 42 ", "+.5e-2", "1_000", "5.", ".5", "1e", "12abc", "1.2.3", "", "9223372036854775808"];
foreach ($strings as $s) { echo (float)$s, ",", (int)$s, ",", is_numeric($s) ? "T" : "F", "|"; }
"#,
    );
    assert_eq!(
        out,
        "0,0,F|0,0,F|0,0,F|0,0,F|0,0,F|INF,0,T|42,42,T|0.005,0,T|1,1,F|5,5,T|0.5,0,T|1,1,F|12,12,F|1.2,1,F|0,0,F|9.2233720368548E+18,9223372036854775807,T|"
    );
}

/// Verifies a string literal and the same string reaching the cast at runtime produce the
/// SAME value: the constant folder and the runtime helper must implement one grammar.
/// A mismatch here means `(float)"0x1A"` answers `0.0` in one path and `26.0` in the other.
#[test]
fn test_string_cast_literal_and_runtime_paths_agree() {
    let out = compile_and_run(
        r#"<?php
$runtime = ["INF", "0x1A", "1_000", " 42 ", "1e", "12abc"];
echo (float)"INF", ",", (int)"INF", "|";
echo (float)"0x1A", ",", (int)"0x1A", "|";
echo (float)"1_000", ",", (int)"1_000", "|";
echo (float)" 42 ", ",", (int)" 42 ", "|";
echo (float)"1e", ",", (int)"1e", "|";
echo (float)"12abc", ",", (int)"12abc", "|";
echo "\n";
foreach ($runtime as $s) { echo (float)$s, ",", (int)$s, "|"; }
"#,
    );
    let (folded, runtime) = out.split_once('\n').expect("two output lines");
    assert_eq!(folded, runtime);
    assert_eq!(folded, "0,0|0,0|1,1|42,42|1,1|12,12|");
}

/// Verifies `intval()` accepts PHP's second `$base` argument positionally and by name, with
/// `strtol()`'s prefix rules: base 0 auto-detects `0x`/`0b`/a leading octal zero, base 16 and
/// base 2 accept their prefix optionally, an out-of-range base yields `0` without raising,
/// and overflow saturates at `PHP_INT_MAX`/`PHP_INT_MIN`.
/// Every expected value is verbatim `LC_ALL=C php` 8.4 output for the same program.
#[test]
fn test_intval_base_positional_and_named() {
    let out = compile_and_run(
        r#"<?php
var_dump(intval("42", 8));
var_dump(intval("0x1A", 16));
var_dump(intval("1A", 16));
var_dump(intval("0x1A", 0));
var_dump(intval("0b101", 0));
var_dump(intval("017", 0));
var_dump(intval("17", 0));
var_dump(intval("z", 36));
var_dump(intval("-0x10", 16));
var_dump(intval("42", base: 8));
var_dump(intval(value: "42", base: 8));
var_dump(intval("42", 1));
var_dump(intval("42", 37));
var_dump(intval(42.9, 8));
var_dump(intval("9223372036854775808", 10));
var_dump(intval("-ffffffffffffffffff", 16));
"#,
    );
    assert_eq!(
        out,
        "int(34)\nint(26)\nint(26)\nint(26)\nint(5)\nint(15)\nint(17)\nint(35)\nint(-16)\n\
int(34)\nint(34)\nint(0)\nint(0)\nint(42)\nint(9223372036854775807)\n\
int(-9223372036854775808)\n"
    );
}

/// Verifies `intval()` applies `$base` only to string subjects when neither the subject nor
/// the base is known at compile time, which is the boxed-`Mixed` runtime dispatch rather than
/// the checker-typed string path. `$argc` is 1 for a binary run without arguments, so the
/// base is 8 and the loop covers string, int, float, bool, and null payloads.
/// Every expected value is verbatim `LC_ALL=C php` 8.4 output for the same program.
#[test]
fn test_intval_base_applies_only_to_runtime_strings() {
    let out = compile_and_run(
        r#"<?php
$values = ["42", 42, 42.9, true, null];
$base = 8 + ($argc - 1);
foreach ($values as $value) {
    var_dump(intval($value, $base));
}
$text = "0x1A" . ($argc > 100 ? "z" : "");
var_dump(intval($text, 0));
var_dump(intval($text, base: 16));
"#,
    );
    assert_eq!(
        out,
        "int(34)\nint(42)\nint(42)\nint(1)\nint(0)\nint(26)\nint(26)\n"
    );
}

/// Keeps explicit two-argument `intval()` silent for an in-range fractional float.
#[test]
fn test_intval_base_float_is_explicit_and_not_deprecated() {
    let out = compile_and_run_capture(
        r#"<?php
$f = (0.1 + 0.2) * $argc;
var_dump(intval($f, 8));
"#,
    );
    assert_eq!(out.stdout, "int(0)\n");
    assert_eq!(out.stderr, "");
}

/// Warns for non-representable explicit float casts without precision deprecations.
#[test]
fn test_explicit_float_to_int_warns_when_not_representable() {
    let out = compile_and_run_capture(
        r#"<?php
$n = $argc;
foreach ([INF * $n, NAN * $n, 1e20 * $n] as $value) {
    var_dump((int)$value);
}
"#,
    );
    assert_eq!(out.stdout, "int(0)\nint(0)\nint(7766279631452241920)\n");
    assert!(
        out.stderr
            .contains("Warning: The float INF is not representable as an int, cast occurred"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr
            .contains("Warning: The float NAN is not representable as an int, cast occurred"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains(
            "Warning: The float 1.0E+20 is not representable as an int, cast occurred"
        ),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("Deprecated:"), "{}", out.stderr);
}

/// Verifies several `(string)` casts of a boxed `mixed` agree with PHP across every payload
/// kind, including two different classes reached through `__toString`.
///
/// The dispatch these casts share is emitted once per program rather than once per site, and
/// no example in the tree happened to exercise the result-producing mode — every one of them
/// reaches the ladder through `echo` instead. Expected output is verbatim `php -n` for the same
/// program: the two objects, then int, float, bool and string payloads taking the scalar path.
#[test]
fn test_repeated_string_casts_of_mixed_agree_with_php_for_every_payload() {
    let out = compile_and_run(
        r#"<?php
class Stamp { public function __toString(): string { return "S"; } }
class Tag { public function __toString(): string { return "T"; } }
function pick(int $i): mixed {
    if ($i === 0) { return new Stamp(); }
    if ($i === 1) { return new Tag(); }
    if ($i === 2) { return 42; }
    if ($i === 3) { return 1.5; }
    if ($i === 4) { return true; }
    return "raw";
}
$a = (string) pick(0);
$b = (string) pick(1);
$c = (string) pick(2);
$d = (string) pick(3);
$e = (string) pick(4);
$f = (string) pick(5);
echo "[$a][$b][$c][$d][$e][$f]";
echo "|", strlen($a) + strlen($b) + strlen($c);
"#,
    );
    assert_eq!(out, "[S][T][42][1.5][1][raw]|4");
}

/// Verifies `(array)` of a returned `array<mixed>` keeps the array alive for its reader.
///
/// The cast is a pass-through for an array whose elements are already mixed, so the cast result
/// IS the call's temporary. Releasing that temporary after the cast freed the array the cast had
/// just returned: `foreach ((array) make(4) ...)` walked freed storage and warned that it was null
/// once the allocator reused the block, and a stored copy counted as empty.
#[test]
fn test_array_cast_of_a_returned_mixed_array_keeps_it_alive() {
    let out = compile_and_run(
        r#"<?php
function make(int $n): array {
    $a = [];
    for ($i = 0; $i < $n; $i++) {
        $a[] = $i % 2 === 0 ? 'v' . $i : $i;
    }
    return $a;
}
$seen = [];
foreach ((array) make(4) as $key => $value) {
    $pad = [$key, $value, str_repeat('z', $key + 1)];
    $seen[] = $key . '=' . $value . ':' . strlen($pad[2]);
}
echo implode(',', $seen), '|';
$copy = (array) make(3);
$other = make(5);
echo count($copy), ':', implode('/', $copy), ':', count($other), "\n";
"#,
    );
    assert_eq!(out, "0=v0:1,1=1:2,2=v2:3,3=3:4|3:v0/1/v2:5\n");
}

/// Runtime boolean casts must re-stamp the result as an int: `echo (int)false` prints `0`
/// while `echo false` prints nothing, even though both share one storage word.
#[test]
fn test_cast_int_from_runtime_false_prints_zero() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
$f = $x > 2;
$t = $x < 2;
echo (int)$f, '|', (int)$t, '|', (int)is_string($x), '|', (int)is_int($x), "\n";
"#,
    );
    assert_eq!(out, "0|1|0|1\n");
}

/// `(int)` on a resource reports its display id, not the raw resource storage word.
#[test]
fn test_cast_int_from_resource_uses_display_id() {
    let out = compile_and_run(
        r#"<?php
echo ((int)STDOUT === get_resource_id(STDOUT)) ? 'T' : 'F', '|';
$f = fopen('php://stdout', 'w');
echo ((int)$f === get_resource_id($f)) ? 'T' : 'F', '|';
echo gettype((int)STDOUT), '|';
echo ((float)STDOUT === (float)get_resource_id(STDOUT)) ? 'T' : 'F', "\n";
"#,
    );
    assert_eq!(out, "T|T|integer|T\n");
}
