//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of strings formatting, including sprintf string, sprintf integer, and sprintf multiple.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Tests sprintf with %s string replacement.
#[test]
fn test_sprintf_string() {
    let out = compile_and_run(r#"<?php echo sprintf("Hello %s", "World");"#);
    assert_eq!(out, "Hello World");
}

/// Verifies string-typed builtin arguments invoke a concrete object's `__toString()` method for
/// both printf-family packing and ordinary internal string-parameter coercion.
#[test]
fn test_string_builtins_coerce_stringable_objects() {
    let out = compile_and_run(
        r#"<?php
class StringBuiltinValue {
    public function __toString(): string {
        return 'banana';
    }
}

$value = new StringBuiltinValue();
echo sprintf('[%s]', $value) . '|' . substr_count($value, 'an');
"#,
    );
    assert_eq!(out, "[banana]|2");
}

/// Tests sprintf with %d integer formatting.
#[test]
fn test_sprintf_int() {
    let out = compile_and_run(r#"<?php echo sprintf("Value: %d", 42);"#);
    assert_eq!(out, "Value: 42");
}

/// Tests sprintf with multiple format specifiers (%s and %d) in one format string.
#[test]
fn test_sprintf_multiple() {
    let out = compile_and_run(r#"<?php echo sprintf("%s is %d", "age", 30);"#);
    assert_eq!(out, "age is 30");
}

/// Tests sprintf with %% escape sequence producing a literal percent sign.
#[test]
fn test_sprintf_percent() {
    let out = compile_and_run(r#"<?php echo sprintf("100%%");"#);
    assert_eq!(out, "100%");
}

/// Tests sprintf with %.2f precision specifier limiting float to two decimal places.
#[test]
fn test_sprintf_precision_float() {
    let out = compile_and_run(r#"<?php echo sprintf("%.2f", 3.14159);"#);
    assert_eq!(out, "3.14");
}

/// Tests sprintf with %10s width specifier right-padding a string to 10 characters.
#[test]
fn test_sprintf_width_string() {
    let out = compile_and_run(r#"<?php echo sprintf("%10s", "hi");"#);
    assert_eq!(out, "        hi");
}

/// Tests sprintf with %-10s left-alignment specifier and pipe delimiter to confirm trailing spaces.
#[test]
fn test_sprintf_left_align_string() {
    let out = compile_and_run(r#"<?php echo sprintf("%-10s|", "hi");"#);
    assert_eq!(out, "hi        |");
}

/// Tests sprintf with %+d force-sign specifier forcing a plus sign on positive integers.
#[test]
fn test_sprintf_plus_sign() {
    let out = compile_and_run(r#"<?php echo sprintf("%+d", 42);"#);
    assert_eq!(out, "+42");
}

/// Tests sprintf with %.5f precision specifier preserving trailing zeros on 1.0.
#[test]
fn test_sprintf_precision_float_trailing_zeros() {
    let out = compile_and_run(r#"<?php echo sprintf("%.5f", 1.0);"#);
    assert_eq!(out, "1.00000");
}

/// Tests sprintf with bare %f default precision (6 decimal places).
#[test]
fn test_sprintf_float_default() {
    let out = compile_and_run(r#"<?php echo sprintf("%f", 3.14);"#);
    assert_eq!(out, "3.140000");
}

/// Tests printf (output to stdout) with %s string replacement.
#[test]
fn test_printf() {
    let out = compile_and_run(r#"<?php printf("Hello %s", "World");"#);
    assert_eq!(out, "Hello World");
}

/// Verifies an integer argument under a `%s` specifier is coerced to its string form,
/// matching PHP's `sprintf("%s", 42)` → "42" rather than producing an empty string.
#[test]
fn test_sprintf_int_under_string_specifier() {
    let out = compile_and_run(r#"<?php echo sprintf("%s", 42);"#);
    assert_eq!(out, "42");
}

/// Verifies a string argument under a `%d` specifier is parsed as a leading-numeric int,
/// matching PHP's `sprintf("%d", "42abc")` → "42" rather than printing a pointer value.
#[test]
fn test_sprintf_string_under_int_specifier() {
    let out = compile_and_run(r#"<?php echo sprintf("%d", "42abc");"#);
    assert_eq!(out, "42");
}

/// Verifies an integer argument under a float specifier is widened to a double,
/// matching PHP's `sprintf("%.1f", 3)` → "3.0".
#[test]
fn test_sprintf_int_under_float_specifier() {
    let out = compile_and_run(r#"<?php echo sprintf("%.1f", 3);"#);
    assert_eq!(out, "3.0");
}

/// Verifies a float argument under a `%d` specifier is truncated toward zero,
/// matching PHP's `sprintf("%d", 3.9)` → "3".
#[test]
fn test_sprintf_float_under_int_specifier() {
    let out = compile_and_run(r#"<?php echo sprintf("%d", 3.9);"#);
    assert_eq!(out, "3");
}

/// Verifies `Mixed` arguments (heterogeneous associative-array values) are coerced to the
/// type each specifier consumes: an int-bearing value under `%d` and a string-bearing value
/// under `%s` both format correctly instead of pushing a zero/garbage payload.
#[test]
fn test_sprintf_mixed_arguments() {
    let out = compile_and_run(
        r#"<?php
$a = ["n" => 42, "s" => "hi"];
echo sprintf("%d", $a["n"]);
echo ",";
echo sprintf("%s", $a["s"]);
"#,
    );
    assert_eq!(out, "42,hi");
}

/// Verifies cross-type `Mixed` formatting matches PHP: a numeric `Mixed` under `%s` stringifies
/// and a non-numeric `Mixed` string under `%d` casts to 0, like `sprintf("%s|%d", 42, "hi")`.
#[test]
fn test_sprintf_mixed_cross_type() {
    let out = compile_and_run(
        r#"<?php
$a = ["n" => 42, "s" => "hi"];
echo sprintf("%s|%d", $a["n"], $a["s"]);
"#,
    );
    assert_eq!(out, "42|0");
}

/// Verifies printf applies the same specifier-driven coercion as sprintf for cross-type
/// arguments (int under `%05d`, plain string), writing the formatted bytes to stdout.
#[test]
fn test_printf_cross_type_arguments() {
    let out = compile_and_run(r#"<?php printf("[%05d] %s", "7abc", 99);"#);
    assert_eq!(out, "[00007] 99");
}

// --- String interpolation ---

/// Tests sscanf with %d parsing an integer from a formatted string.
#[test]
fn test_sscanf_int() {
    let out = compile_and_run(
        r#"<?php
$result = sscanf("Age: 25", "Age: %d");
echo $result[0];
"#,
    );
    assert_eq!(out, "25");
}

/// Tests sscanf with %s parsing a word from a formatted string.
#[test]
fn test_sscanf_string() {
    let out = compile_and_run(
        r#"<?php
$result = sscanf("Name: Alice", "Name: %s");
echo $result[0];
"#,
    );
    assert_eq!(out, "Alice");
}

/// Tests sscanf with multiple format specifiers (%s and %d) parsing two values into an array.
#[test]
fn test_sscanf_multiple() {
    let out = compile_and_run(
        r#"<?php
$result = sscanf("John 30", "%s %d");
echo $result[0] . " " . $result[1];
"#,
    );
    assert_eq!(out, "John 30");
}

/// Verifies `%f` produces a PHP float rather than preserving its source spelling.
#[test]
fn test_sscanf_float() {
    let out = compile_and_run(
        r#"<?php
$r = sscanf("Pi: 3.14", "Pi: %f");
echo $r[0];
"#,
    );
    assert_eq!(out, "3.14");
}

/// Verifies `%f` accepts a leading sign and exponent and returns the parsed numeric value.
#[test]
fn test_sscanf_float_negative_and_exponent() {
    let out = compile_and_run(
        r#"<?php
$r = sscanf("-2.5e3", "%f");
echo $r[0];
"#,
    );
    assert_eq!(out, "-2500");
}

/// Verifies `%f` composes with `%s` and `%d` while preserving each PHP scalar type.
#[test]
fn test_sscanf_float_mixed_with_string_and_int() {
    let out = compile_and_run(
        r#"<?php
$r = sscanf("alice 1.5 30", "%s %f %d");
echo $r[0] . "|" . $r[1] . "|" . $r[2];
"#,
    );
    assert_eq!(out, "alice|1.5|30");
}

/// Verifies scanner arrays contain PHP-typed values for every supported conversion.
#[test]
fn test_sscanf_returns_typed_mixed_array() {
    let out = compile_and_run(
        r#"<?php
$r = sscanf("12 3.5 pear", "%d %f %s");
echo gettype($r[0]) . ":" . $r[0];
echo "|" . gettype($r[1]) . ":" . $r[1];
echo "|" . gettype($r[2]) . ":" . $r[2];
"#,
    );
    assert_eq!(out, "integer:12|double:3.5|string:pear");
}

/// Verifies by-reference outputs are created, typed, written, and counted in source order.
#[test]
fn test_sscanf_writes_variadic_output_variables() {
    let out = compile_and_run(
        r#"<?php
$count = sscanf("\033[12;34R", "\033[%d;%dR", $row, $column);
echo $count . "|" . gettype($row) . ":" . $row;
echo "|" . gettype($column) . ":" . $column;
"#,
    );
    assert_eq!(out, "2|integer:12|integer:34");
}

/// Verifies missing conversions leave the corresponding output untouched, as php does.
#[test]
fn test_sscanf_missing_output_stays_untouched() {
    let out = compile_and_run(
        r#"<?php
$first = 99;
$second = "old";
$count = sscanf("12", "%d %d", $first, $second);
echo $count . "|" . $first . "|" . gettype($second);
"#,
    );
    assert_eq!(out, "1|12|string");
}

/// The string-search builtins must coerce a Mixed/Union haystack (e.g. a
/// `string|false` value, as returned by stream_socket_get_name) to a real
/// string before searching. The bug: they passed the boxed Mixed cell straight
/// to the runtime helper (no coerce_to_string), which found no match on x86_64.
/// The fix routes the operands through emit_string_arg. `$h` here is Union via
/// the ternary, exercising the coercion on both arches.
#[test]
fn test_string_search_with_mixed_haystack() {
    let out = compile_and_run(
        r#"<?php
$h = (strlen("x") > 0) ? "hello world" : false;
echo "p=" . strpos($h, "world");
echo "|c=" . (str_contains($h, "world") ? "Y" : "N");
echo "|s=" . (str_starts_with($h, "hello") ? "Y" : "N");
echo "|e=" . (str_ends_with($h, "world") ? "Y" : "N");
echo "|ss=[" . strstr($h, "wor") . "]";
echo "|r=" . strrpos($h, "o");
"#,
    );
    assert_eq!(out, "p=6|c=Y|s=Y|e=Y|ss=[world]|r=7");
}

/// Verifies compiled PHP output for vsprintf vprintf vfprintf.
#[test]
fn test_vsprintf_vprintf_vfprintf() {
    // OOS Phase G: vsprintf/vprintf/vfprintf format with the arguments supplied
    // as an array (the __rt_vsprintf bridge pushes one tagged record per element
    // and tail-calls __rt_sprintf). Covers a heterogeneous Mixed array, a
    // homogeneous int array, and a string array, plus vprintf's stdout write +
    // length return and vfprintf writing to a php://temp stream.
    let out = compile_and_run(
        r#"<?php
echo vsprintf("%s is %d (%.1f)", ["age", 42, 3.5]);
echo "|" . vsprintf("%d-%d-%d", [1, 2, 3]);
echo "|" . vsprintf("%s/%s", ["a", "b"]);
$n = vprintf("|[%s=%d]", ["x", 7]);
echo "|n=" . $n;
$f = fopen("php://temp", "w+");
$m = vfprintf($f, "%d:%s", [9, "z"]);
rewind($f);
echo "|f=" . stream_get_contents($f) . "|m=" . $m;
fclose($f);
"#,
    );
    assert_eq!(out, "age is 42 (3.5)|1-2-3|a/b|[x=7]|n=6|f=9:z|m=3");
}

/// Unadorned decimal conversions use the direct digit formatter, while flags, width,
/// precision, unsigned and hexadecimal spellings keep libc's exact field rules.
#[test]
fn test_vsprintf_plain_decimal_fast_path() {
    let out = compile_and_run(
        r#"<?php
function runtime_format(string $format, mixed $value): string {
    return sprintf($format, $value);
}
$values = [PHP_INT_MIN, -42, 0, 7];
echo vsprintf("%d,%d,%d,%d", $values), "|";
echo runtime_format("%d", PHP_INT_MIN), "|";
echo runtime_format("%05d", 42), "|";
echo runtime_format("%+d", 42), "|";
echo runtime_format("%.3d", 42), "|";
echo runtime_format("%u", -1), "|";
echo runtime_format("%x", 255), "|";
echo runtime_format("%5d", 42), "\n";
"#,
    );
    assert_eq!(
        out,
        "-9223372036854775808,-42,0,7|-9223372036854775808|00042|+42|42|18446744073709551615|ff|   42\n"
    );
}

/// `printf()` returns the number of bytes written, matching PHP. Regression for
/// an x86_64-specific bug where the byte count was parked in `rcx` across the
/// `write` syscall — which the `syscall` instruction clobbers — so the return
/// value was garbage on x86_64 while correct on ARM64.
#[test]
fn test_printf_returns_byte_count() {
    let out = compile_and_run(
        r#"<?php
$n = printf("[%s=%d]", "x", 42);
echo "|n=" . $n;
"#,
    );
    assert_eq!(out, "[x=42]|n=6");
}

/// A runtime format must defer non-scalar Mixed coercion until the conversion character is
/// known. This covers every heap/native tag that previously fell through as a raw pointer or
/// handle: arrays, objects, resources, and callable descriptors.
#[test]
fn test_sprintf_runtime_format_preserves_non_scalar_mixed_semantics() {
    let out = compile_and_run(
        r#"<?php
class SprintfLabel {
    public function __toString(): string { return "OBJ"; }
}
function format_mixed(string $format, mixed $value): string {
    return sprintf($format, $value);
}
$nonempty = [7];
$empty = [];
$object = new SprintfLabel();
$resource = fopen("php://temp", "w+");
$callable = fn(): int => 1;
echo format_mixed("%s", $nonempty), "|", format_mixed("%d", $nonempty), "|", format_mixed("%f", $nonempty), "|";
echo format_mixed("%d", $empty), "|", format_mixed("%f", $empty), "|";
echo format_mixed("[x=%8s]", $object), "|", format_mixed("%d", $object), "|", format_mixed("%f", $object), "|";
echo format_mixed("%s", $resource), "|", format_mixed("%d", $resource), "|", format_mixed("%f", $resource), "|";
echo format_mixed("%d", $callable), "|", format_mixed("%f", $callable);
"#,
    );
    let parts = out.split('|').collect::<Vec<_>>();
    assert_eq!(
        &parts[..8],
        &["Array", "1", "1.000000", "0", "0.000000", "[x=     OBJ]", "1", "1.000000"]
    );
    let resource_id = parts[8]
        .strip_prefix("Resource id #")
        .unwrap_or_else(|| panic!("unexpected resource rendering: {}", parts[8]));
    assert_eq!(parts[9], resource_id);
    assert_eq!(parts[10], format!("{resource_id}.000000"));
    assert_eq!(&parts[11..], &["1", "1.000000"]);
}

/// Verifies false keeps PHP's empty-string `%s` rendering when the format or value is dynamic.
#[test]
fn test_sprintf_runtime_bool_string_conversion() {
    let out = compile_and_run(
        r#"<?php
$format = "[%s]";
$values = [false, true];
echo sprintf($format, false), "|";
echo sprintf($format, true), "|";
echo sprintf($format, $values[0]), "|";
echo sprintf($format, $values[1]), "|";
echo vsprintf($format, [false]), "|", vsprintf($format, [true]);
"#,
    );
    assert_eq!(out, "[]|[1]|[]|[1]|[]|[1]");
}

/// Verifies literal and runtime formats preserve statically typed non-scalar PHP casts.
#[test]
fn test_sprintf_static_non_scalars_use_deferred_runtime_coercion() {
    let out = compile_and_run(
        r#"<?php
class StaticFormatLabel {
    public int $id = 7;
    public function __toString(): string { return "label:" . $this->id; }
}
$array = [4, 5];
$empty = [];
$object = new StaticFormatLabel();
$resource = fopen("php://memory", "r+");
$string = "%s";
$integer = "%d";
echo sprintf("%s|%d|%d", $array, $array, $empty), "|";
echo sprintf($string, $array), "|", sprintf($integer, $array), "|";
echo sprintf("%s|%d", $object, $object), "|";
echo sprintf($string, $object), "|", sprintf($integer, $object), "|";
echo sprintf($string, $resource), "|", sprintf($integer, $resource);
"#,
    );
    let parts = out.split('|').collect::<Vec<_>>();
    assert_eq!(
        &parts[..9],
        &["Array", "1", "0", "Array", "1", "label:7", "1", "label:7", "1"]
    );
    let resource_id = parts[9]
        .strip_prefix("Resource id #")
        .unwrap_or_else(|| panic!("unexpected resource rendering: {}", parts[9]));
    assert_eq!(parts[10], resource_id);
}

/// A callable under a dynamic `%s` conversion must fail in a controlled way instead of
/// formatting its descriptor address as a decimal integer.
#[test]
fn test_sprintf_runtime_format_rejects_non_stringable_callable_without_pointer_output() {
    let err = compile_and_run_expect_failure(
        r#"<?php
function format_mixed(string $format, mixed $value): string {
    return sprintf($format, $value);
}
$callable = fn(): int => 1;
echo format_mixed("%s", $callable);
"#,
    );
    assert!(
        err.contains("Object of class Closure could not be converted to string"),
        "{err}"
    );
}

/// Non-stringable native objects and Closure values must raise a catchable PHP `Error`.
#[test]
fn test_sprintf_non_stringable_values_raise_catchable_error() {
    let out = compile_and_run(
        r#"<?php
class SprintfPlainObject {}
$values = [new SprintfPlainObject(), fn(): int => 1];
foreach ($values as $value) {
    try {
        echo sprintf("%s", $value);
    } catch (Throwable $error) {
        echo get_class($error), ":", $error->getMessage(), "|";
    }
}
"#,
    );
    assert_eq!(
        out,
        "Error:Object of class SprintfPlainObject could not be converted to string|\
Error:Object of class Closure could not be converted to string|"
    );
}

/// Deferred array and object conversions emit PHP warnings and honor `@` suppression.
#[test]
fn test_sprintf_deferred_conversion_warnings_match_php_and_support_suppression() {
    let output = compile_and_run_capture(
        r#"<?php
class SprintfNumericWarning {}
$object = new SprintfNumericWarning();
$closure = fn(): int => 1;
echo sprintf("%s|%d|%f|%d|%f", [1], $object, $object, $closure, $closure), "|";
echo @sprintf("%s|%d|%f", [1], $object, $closure);
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "Array|1|1.000000|1|1.000000|Array|1|1.000000");
    assert_eq!(normalize_diagnostic_text(&output.stderr), "Warning: Array to string conversion\n\
Warning: Object of class SprintfNumericWarning could not be converted to int\n\
Warning: Object of class SprintfNumericWarning could not be converted to float\n\
Warning: Object of class Closure could not be converted to int\n\
Warning: Object of class Closure could not be converted to float\n"
    );
}

/// The array-backed bridge shares the same deferred non-scalar records as direct sprintf;
/// object, array, resource, and callable elements must therefore retain identical semantics.
#[test]
fn test_vsprintf_preserves_non_scalar_mixed_records() {
    let out = compile_and_run(
        r#"<?php
class VsprintfLabel {
    public function __toString(): string { return "VOBJ"; }
}
$object = new VsprintfLabel();
$array = [7];
$resource = fopen("php://temp", "w+");
$callable = fn(): int => 1;
echo vsprintf("[v=%s]", [$object, 0]), "|";
echo vsprintf("%d", [$array, 0]), "|";
echo vsprintf("%s", [$resource, 0]), "|", vsprintf("%d", [$resource, 0]), "|";
echo vsprintf("%d", [$callable, 0]);
"#,
    );
    let parts = out.split('|').collect::<Vec<_>>();
    assert_eq!(&parts[..2], &["[v=VOBJ]", "1"]);
    let resource_id = parts[2]
        .strip_prefix("Resource id #")
        .unwrap_or_else(|| panic!("unexpected resource rendering: {}", parts[2]));
    assert_eq!(parts[3], resource_id);
    assert_eq!(parts[4], "1");
}

/// Nullable integers use a two-word `TaggedScalar` under the default null representation;
/// runtime formats must keep 42 and distinguish null for `%s`/`%d`.
#[test]
fn test_sprintf_runtime_format_preserves_default_tagged_nullable_int() {
    let source = r#"<?php
function format_nullable(string $format, ?int $value): string {
    return sprintf($format, $value);
}
echo format_nullable("%d", 42), "|", format_nullable("%s", 42), "|";
echo format_nullable("%d", null), "|[", format_nullable("%s", null), "]";
"#;
    assert_eq!(compile_and_run_tagged(source), "42|42|0|[]");
}

// --- printf-family memory safety and PHP conversion parity ---

/// A field width wider than the per-conversion scratch buffer must produce padding bytes
/// only. Regression for an out-of-bounds stack read: the helper used to copy `snprintf`'s
/// "would have written" return value out of a 128-byte stack buffer, so `sprintf("[%300s]",
/// "x")` leaked ~170 bytes of live stack (including pointers) into the result string.
#[test]
fn test_sprintf_wide_width_emits_only_padding() {
    let out = compile_and_run(
        r#"<?php
$r = sprintf("[%300s]", "x");
echo strlen($r), "|", bin2hex($r) === "5b" . str_repeat("20", 299) . "78" . "5d" ? "clean" : "leak";
"#,
    );
    assert_eq!(out, "302|clean");
}

/// A `%s` operand longer than the old 128-byte null-termination buffer must survive intact.
/// The helper used to clamp string operands to 127 bytes.
#[test]
fn test_sprintf_long_string_argument_is_not_truncated() {
    let out = compile_and_run(r#"<?php echo strlen(sprintf("%s", str_repeat("a", 200)));"#);
    assert_eq!(out, "200");
}

/// A width past `INT_MAX` must be a controlled error, not silent stack corruption. The
/// specifier used to be copied byte-for-byte into a 32-byte stack buffer, so a 40-digit
/// width overwrote adjacent frame slots and a 300-digit width overwrote the saved return
/// address (these binaries carry no stack canary).
#[test]
fn test_sprintf_overlong_width_reports_runtime_error() {
    let err = compile_and_run_expect_failure(
        r#"<?php echo sprintf("%" . str_repeat("9", 300) . "s", "x");"#,
    );
    assert!(
        err.contains("Width must be between 0 and 2147483647"),
        "{err}"
    );
}

/// Formatted results must move beyond the shared 64 KiB scratch arena without truncation or
/// corruption. This covers a large `%s` operand, a dynamically-built literal-only format,
/// and width padding, which exercise the conversion and literal append paths independently.
#[test]
fn test_sprintf_result_larger_than_scratch_grows_without_truncation() {
    let out = compile_and_run(
        r#"<?php
$subject = str_repeat("a", 70000);
$conversion = sprintf("%s", $subject);
$literal = sprintf(str_repeat(".", 66000));
$padded = sprintf("%70000s", "x");
echo strlen($conversion), "|", strlen($literal), "|", strlen($padded), "|", $padded[69999];
"#,
    );
    assert_eq!(out, "70000|66000|70000|x");
}

/// A representable width that exceeds the configured heap ceiling must still fail through the
/// shared allocation-overflow path rather than attempting a wrapped or out-of-bounds write.
#[test]
fn test_sprintf_result_larger_than_heap_reports_runtime_error() {
    let err = compile_and_run_expect_failure(r#"<?php echo sprintf("%2000000000s", "x");"#);
    assert!(err.contains("Possible integer overflow in memory allocation"), "{err}");
}

/// A format string that consumes more arguments than were supplied must stop instead of
/// reading past the pushed argument records on the caller's stack.
#[test]
fn test_sprintf_missing_argument_reports_runtime_error() {
    let err = compile_and_run_expect_failure(r#"<?php $f = "%s%s"; echo sprintf($f, "a");"#);
    assert!(err.contains("too few arguments"), "{err}");
}

/// Conversion characters PHP does not define must never be forwarded to libc `snprintf`
/// (which would expose `%n`, an arbitrary-write primitive). PHP raises a `ValueError`.
#[test]
fn test_sprintf_unknown_specifier_reports_runtime_error() {
    let err = compile_and_run_expect_failure(r#"<?php $f = "%n"; echo sprintf($f, 5);"#);
    assert!(err.contains("Unknown format specifier"), "{err}");
}

/// `%b` renders binary, matching PHP's `sprintf("%b", 5)` → `101`. libc has no portable
/// `%b`, so the old code emitted the literal specifier text instead.
#[test]
fn test_sprintf_binary_specifier() {
    let out = compile_and_run(
        r#"<?php echo sprintf("%b", 5), "|", sprintf("%b", 0), "|", sprintf("%'x5b", 5);"#,
    );
    assert_eq!(out, "101|0|xx101");
}

/// `%F` is PHP's locale-independent fixed-point conversion and must format like `%f`.
#[test]
fn test_sprintf_uppercase_fixed_point() {
    let out = compile_and_run(r#"<?php echo sprintf("%F", 3.5);"#);
    assert_eq!(out, "3.500000");
}

/// `%E` must render the uppercase scientific form. It used to build the invalid libc
/// format `%llE`, printing an uninitialized register as a denormal.
#[test]
fn test_sprintf_uppercase_scientific() {
    let out = compile_and_run(r#"<?php echo sprintf("%E", 12345.678);"#);
    assert_eq!(out, "1.234568E+4");
}

/// PHP does not zero-pad the `%e`/`%E` exponent to two digits the way C does.
#[test]
fn test_sprintf_exponent_is_not_zero_padded() {
    let out = compile_and_run(
        r#"<?php echo sprintf("%e", 12345.678), "|", sprintf("%e", 1.0), "|", sprintf("%e", 1e-100), "|", sprintf("%.3e", 12345.678);"#,
    );
    assert_eq!(out, "1.234568e+4|1.000000e+0|1.000000e-100|1.235e+4");
}

/// PHP's `%f`/`%e` renderer drops the sign of negative zero, while `%g` keeps it.
#[test]
fn test_sprintf_negative_zero() {
    let out = compile_and_run(
        r#"<?php echo sprintf("%f", -0.0), "|", sprintf("%e", -0.0), "|", sprintf("%g", -0.0);"#,
    );
    assert_eq!(out, "0.000000|0.000000e+0|-0");
}

/// PHP's `N$` explicit argument numbers select an operand without advancing the sequential
/// cursor, so one argument can be formatted twice.
#[test]
fn test_sprintf_positional_arguments() {
    let out = compile_and_run(
        r#"<?php echo sprintf('%1$s-%1$s', "x"), "|", sprintf('%2$s %1$s', "a", "b");"#,
    );
    assert_eq!(out, "x-x|b a");
}

/// PHP's `'X` flag sets a custom pad character; `X` must not be mistaken for the width or
/// the conversion character.
#[test]
fn test_sprintf_custom_pad_character() {
    let out = compile_and_run(
        r#"<?php echo sprintf("%'.4f", 1.5), "|", sprintf("%'x10d", -42), "|", sprintf("%'*8.3f", -1.5), "|", sprintf("%-'x10s", "ab");"#,
    );
    assert_eq!(out, "1.500000|xxxxxxx-42|**-1.500|abxxxxxxxx");
}

/// Zero padding is inserted after a leading sign, matching PHP's `sprintf("%05d", -42)`.
#[test]
fn test_sprintf_zero_padding_follows_the_sign() {
    let out = compile_and_run(
        r#"<?php echo sprintf("%05d", -42), "|", sprintf("%010.2f", -1.5), "|", sprintf("%08.3f", -1.5);"#,
    );
    assert_eq!(out, "-0042|-000001.50|-001.500");
}

/// PHP appends `%c` without applying width or padding, and clamps float precision to 53
/// digits instead of rendering an unbounded fraction.
#[test]
fn test_sprintf_char_and_precision_limits() {
    let out = compile_and_run(
        r#"<?php echo sprintf("%5c", 65), "|", strlen(sprintf("%.100f", 1.5)), "|", sprintf("%.5d", 42);"#,
    );
    assert_eq!(out, "A|55|42");
}

/// When the conversion character and the packed operand disagree the runtime must coerce the
/// operand, never print it as a raw pointer. This happens with a format string built at
/// runtime, with `v*printf()` over a heterogeneous array, and with `%1$s`/`%1$d` naming the
/// same argument under two conversions.
#[test]
fn test_sprintf_operand_type_mismatch_is_coerced_not_leaked() {
    let out = compile_and_run(
        r#"<?php
$f = "%d";
echo sprintf($f, "42");
echo "|" . vsprintf("%d", ["42"]);
echo "|" . vsprintf("%f", ["3.5"]);
$g = "%s";
echo "|" . sprintf($g, 42);
echo "|" . sprintf('%1$s %1$d %1$s', "7");
echo "|" . sprintf('%1$s %1$f', "3.5");
"#,
    );
    assert_eq!(out, "42|42|3.500000|42|7 7 7|3.5 3.500000");
}

/// Verifies `sprintf()` keeps a `mixed` argument when the format string is not a literal.
///
/// The test above already covered a runtime format string — but with a STATICALLY TYPED value
/// (`$f = "%d"; sprintf($f, "42")`), which is why it passed while this was broken. The defect
/// needed BOTH halves: no literal format, so no conversion category is known at compile time,
/// AND a `mixed` operand, which then fell into the argument packer's catch-all arm and was
/// pushed as a zero payload tagged as an integer.
///
/// A heterogeneous array produces exactly that pair, and it is the shape real code writes: a
/// table of `[format, value]` rows. Every row below printed `0` before.
///
/// `echo` rendered the same values correctly throughout, which is what made this read as a
/// formatting bug rather than an argument-marshalling one.
#[test]
fn test_sprintf_keeps_a_mixed_argument_under_a_runtime_format() {
    let out = compile_and_run(
        r#"<?php
foreach ([["%5d", 42], ["%x", 255], ["%s", "hi"], ["%.2f", 1.5], ["%d", true]] as $row) {
    echo "[", sprintf($row[0], $row[1]), "]";
}
"#,
    );
    assert_eq!(out, "[   42][ff][hi][1.50][1]");
}

/// Verifies a `null` argument formats as PHP's empty string, not as the internal null sentinel.
///
/// `vsprintf("%s", [null])` answered `9223372036854775806` — `0x7FFF_FFFF_FFFF_FFFE`, the raw
/// null sentinel, printed straight into the output. The record ladder sent a boxed null down its
/// "anything else, treat as an integer" arm, whose payload is that sentinel.
///
/// PHP renders `null` as `""` under `%s` and `0` under `%d`. Packing it as a ZERO-LENGTH STRING
/// gives both, because the formatter already guards a null string pointer on every conversion
/// path. Both spellings are asserted: they now share one ladder, and this is the assertion that
/// would catch them drifting apart again.
#[test]
fn test_null_formats_as_empty_string_not_the_internal_sentinel() {
    let out = compile_and_run(
        r#"<?php
echo "[", sprintf("%s", null), "]";
echo "[", vsprintf("%s", [null]), "]";
echo "[", sprintf("%d", null), "]";
echo "[", vsprintf("%d", [null]), "]";
$f = "%s";
echo "[", sprintf($f, null), "]";
"#,
    );
    assert_eq!(out, "[][][0][0][]");
}

/// Releases the `(string)` copy of a Mixed format once `sprintf()`/`vsprintf()` returns.
///
/// Both formatters write a new string, but they sat in the "may alias an argument" bucket, so
/// the cast copy of a boxed format lived as long as the result: four blocks per iteration here.
/// Expected output is `php -n` 8.5's.
#[test]
fn test_sprintf_with_a_mixed_format_releases_its_string_copy() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function a(mixed $format, mixed $v): string { return \sprintf($format, $v, "q$v"); }
function b(string $f, array $vals): string { return vsprintf($f, $vals) . sprintf('%05.1f|%s', 3.14159, strtoupper($f)); }
function c(?string $f): string { return sprintf($f ?? '%s-%s', 'x', 'y'); }
$f = $argc > 5 ? 1 : '<%s|%s>';
for ($i = 0; $i < 4; $i++) {
    $r = a($f, "v$i") . b('%s+%d', ["s$i", $i]) . c($argc > 5 ? 'z' : null) . sprintf('plain');
}
echo $r, "\n";
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "<v3|qv3>s3+3003.1|%S+%Dx-yplain\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Formats the values of a boxed `array` parameter, a keyed array or a call result in order.
///
/// `__rt_vsprintf` walks packed slots, and a source `array` parameter arrives boxed, so
/// `vsprintf('%s+%s', $vals)` printed two addresses. Expected output is `php -n` 8.5's.
#[test]
fn test_vsprintf_lists_boxed_and_keyed_value_arrays() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function b(string $f, array $vals): string { return vsprintf($f, $vals); }
function vals(int $i): array { return ['k' => "s$i", 'n' => $i]; }
function m(mixed $v): string { return vsprintf('%s/%s', $v); }
$i = $argc;
for ($j = 0; $j < 3; $j++) {
    $r = vsprintf('%s+%d', ["s$i", $i]) . "|" . b('%s+%d', ["s$i", $i]) . "|" . b('%s+%s', ['a', 'b'])
        . "|" . vsprintf('%s=%s', ['x' => 'u', 'y' => "w$i"]) . "|" . vsprintf('%s~%d', vals($i))
        . "|" . m($argc > 5 ? 1 : ["p$i", 'q']);
}
echo $r, "\n";
vprintf("%s-%s\n", vals($i));
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "s1+1|s1+1|a+b|u=w1|s1~1|p1/q\ns1-1\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Unpacks a spread into the values of `sprintf()` and `printf()`.
///
/// Each source argument became one packed record, so `sprintf('%s+%d', ...$m)` formatted the
/// array itself ("Array to string conversion") and then failed with too few arguments.
/// Expected output is `php -n` 8.5's.
#[test]
fn test_sprintf_and_printf_unpack_a_spread_argument() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$i = $argc;
$m = ["s$i", $i];
echo sprintf('%s+%d', ...$m), "|", sprintf('%s-%s', ...['x', 'y']), "|", sprintf('%s:%s', 'a', ...['b']), "\n";
function f(array $a): string { return sprintf('%s/%s', ...$a); }
echo f(['p', 'q']), "\n";
printf("%s=%s\n", ...$m);
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "s1+1|x-y|a:b\np/q\ns1=1\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A literal single `%d`/`%s` conversion takes the direct scalar-string path, preserving PHP's
/// signed 64-bit range, negative values, and scalar `%s` coercions.
#[test]
fn test_sprintf_single_conversion_shortcut_matches_php() {
    let out = compile_and_run(
        r#"<?php
echo sprintf("%d", 0), "|",
     sprintf("%d", 42), "|",
     sprintf("%d", -7), "|",
     sprintf("%d", 9223372036854775807), "|",
     sprintf("%d", -9223372036854775807 - 1), "|",
     sprintf("%s", "hi"), "|",
     sprintf("%s", 12), "|",
     sprintf("%s", 1.5), "|",
     sprintf("%s", true), "|",
     sprintf("%s", false), "\n";
"#,
    );
    assert_eq!(
        out,
        "0|42|-7|9223372036854775807|-9223372036854775808|hi|12|1.5|1|\n"
    );
}

/// Width, flags, escapes, and non-decimal conversions must keep the general formatter.
#[test]
fn test_sprintf_single_conversion_shortcut_leaves_other_formats_alone() {
    let out = compile_and_run(
        r#"<?php
echo sprintf("%05d", 42), "|",
     sprintf("%d%%", 3), "|",
     sprintf("%x", 255), "|",
     sprintf("%d", 3.9), "\n";
"#,
    );
    assert_eq!(out, "00042|3%|ff|3\n");
}

/// Boxed `%d` values read an integer cell inline and fall back to the general formatter for
/// floats, numeric strings, booleans, null, and other runtime tags.
#[test]
fn test_sprintf_boxed_d_uses_integer_fast_path_with_runtime_fallback() {
    let out = compile_and_run(
        r#"<?php
$a = 3.9;
$b = "42";
$c = true;
$d = false;
$e = null;
$f = 7;
echo sprintf("%d", $a), "|", sprintf("%d", $b), "|", sprintf("%d", $c), "|",
     sprintf("%d", $d), "|", sprintf("%d", $e), "|", sprintf("%d", $f), "\n";
"#,
    );
    assert_eq!(out, "3|42|1|0|0|7\n");
}

/// `pack()` emits PHP's exact byte order for hex, integer, and padded string formats.
#[test]
fn test_pack_binary_formats() {
    let out = compile_and_run(
        r#"<?php
echo bin2hex(pack("H*", "fffe000000099999")), "\n";
echo bin2hex(pack("C*", 1, 2, 255)), "\n";
echo bin2hex(pack("n", 0x1234)), "\n";
echo bin2hex(pack("V", 0x12345678)), "\n";
echo bin2hex(pack("s", 0x1234)), "\n";
echo bin2hex(pack("S", 0x1234)), "\n";
echo bin2hex(pack("n", 0x1234)), "\n";
echo bin2hex(pack("l", 0x12345678)), "\n";
echo bin2hex(pack("L", 0x12345678)), "\n";
echo bin2hex(pack("N", 0x12345678)), "\n";
echo bin2hex(pack("q", 0x0102030405060708)), "\n";
echo bin2hex(pack("J", 0x0102030405060708)), "\n";
echo bin2hex(pack("P", 0x0102030405060708)), "\n";
echo bin2hex(pack("a4", "hi")), "\n";
echo bin2hex(pack("Z3", "abcd")), "\n";
echo bin2hex(pack("Z*", "abc")), "\n";
echo bin2hex(pack("i", 0x12345678)), "\n";
echo bin2hex(pack("I", 0x12345678)), "\n";
"#,
    );
    assert_eq!(out, "fffe000000099999\n0102ff\n1234\n78563412\n3412\n3412\n1234\n78563412\n78563412\n12345678\n0807060504030201\n0102030405060708\n0807060504030201\n68690000\n616200\n61626300\n78563412\n78563412\n");
}

/// A namespaced `pack()` is a distinct symbol and does not suppress the global builtin.
#[test]
fn test_pack_namespaced_override_keeps_global_builtin() {
    let out = compile_and_run(
        r#"<?php
namespace App;
function pack(string $format): string { return "local:" . $format; }
echo bin2hex(\pack("C", 1)), "|", pack("x"), "\n";
"#,
    );
    assert_eq!(out, "01|local:x\n");
}

/// Odd hex counts pad the final nibble with `0`, and surplus values warn like php-src.
#[test]
fn test_pack_odd_hex_counts_and_unused_arguments() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function(int $errno, string $msg): bool { echo "W:", $msg, "\n"; return true; });
echo bin2hex(pack("H1", "ab")), "|",
     bin2hex(pack("H3", "abcd")), "|",
     bin2hex(pack("h3", "abcd")), "\n";
echo bin2hex(pack("H*", "aG")), "|", bin2hex(pack("h*", "aG")), "\n";
try { pack("X3*", "ab"); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
pack("C", 1, 2);
"#,
    );
    assert_eq!(
        out,
        "a0|abc0|ba0c\nW:pack(): Type H: illegal hex digit G\na0|\
         W:pack(): Type h: illegal hex digit G\n0a\n\
         Type *: unknown format code\nW:pack(): 1 arguments unused\n"
    );
}

/// `pack()` distinguishes an explicit zero count from an omitted one, backs up with `X`, and
/// raises PHP's missing-argument ValueErrors.
#[test]
fn test_pack_zero_count_backup_and_missing_arguments() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function(int $errno, string $msg): bool { echo "W:", $msg, "\n"; return true; });
echo "empty:", bin2hex(pack("C0")), "|", bin2hex(pack("C*")), "\n";
echo "x:", bin2hex(pack("C2X", 1, 2)), "|", bin2hex(pack("C2X0", 1, 2)), "\n";
echo "xstar:", bin2hex(pack("C2X*", 1, 2)), "\n";
foreach (["C", "C2", "a0", "H*"] as $f) {
    try { pack($f); }
    catch (Throwable $e) { echo $f, ":", $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "empty:|\nx:01|0102\nxstar:W:pack(): Type X: '*' ignored\n01\nC:Type C: too few arguments\nC2:Type C: too few arguments\na0:Type a: not enough arguments\nH*:Type H: not enough arguments\n"
    );
}

/// A fixed hex count larger than the source truncates at the available nibbles instead of
/// emitting zero-filled phantom bytes, and warns once before any illegal-digit diagnostic.
#[test]
fn test_pack_hex_exhaustion_truncates_and_warns() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function(int $errno, string $msg): bool { echo "W:", $msg, "\n"; return true; });
$a = bin2hex(pack("H4", "ab"));
$b = bin2hex(pack("H6", "abcd"));
$c = bin2hex(pack("h4", "ab"));
$d = bin2hex(pack("H2", "a"));
$e = bin2hex(pack("H3", "ab"));
$f = bin2hex(pack("H*", "abc"));
$g = bin2hex(pack("H6", "z"));
echo "$a|$b|$c|$d|$e|$f|$g\n";
"#,
    );
    assert_eq!(
        out,
        "W:pack(): Type H: not enough characters in string\n\
         W:pack(): Type H: not enough characters in string\n\
         W:pack(): Type h: not enough characters in string\n\
         W:pack(): Type H: not enough characters in string\n\
         W:pack(): Type H: not enough characters in string\n\
         W:pack(): Type H: not enough characters in string\n\
         W:pack(): Type H: illegal hex digit z\n\
         ab|abcd|ba|a0|ab|abc0|00\n"
    );
}

/// A `*` after an explicit count is an unknown code for a non-consuming format, while a
/// consuming format reports its own missing arguments first, as php-src's first pass does.
#[test]
fn test_pack_star_after_count_reports_php_code() {
    let out = compile_and_run(
        r#"<?php
foreach ([["C3*", [1]], ["C3*", [1, 2, 3, 4]], ["X3*", ["x"]], ["x3*", []], ["@3*", []]] as [$f, $args]) {
    try { pack($f, ...$args); }
    catch (ValueError $e) { echo $f, ":", $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "C3*:Type C: too few arguments\n\
         C3*:Type *: unknown format code\n\
         X3*:Type *: unknown format code\n\
         x3*:Type *: unknown format code\n\
         @3*:Type *: unknown format code\n"
    );
}

/// `pack()` emits IEEE-754 single and double bytes in machine and explicit byte order.
#[test]
fn test_pack_float_formats() {
    let out = compile_and_run(
        r#"<?php
echo bin2hex(pack("f", 1.5)), "|", bin2hex(pack("d", 1.5)), "|", bin2hex(pack("G", 1.5)), "|", bin2hex(pack("g", -0.1)), "|", bin2hex(pack("e", 0.0)), "|", bin2hex(pack("E", 1.5)), "\n";
echo bin2hex(pack("f2", 1.5, -0.1)), "\n";
"#,
    );
    assert_eq!(
        out,
        "0000c03f|000000000000f83f|3fc00000|cdccccbd|0000000000000000|3ff8000000000000\n0000c03fcdccccbd\n"
    );
}

/// `@n` sets an absolute output position: a shorter buffer is zero-filled, a longer one is
/// truncated so the following formats overwrite from `n`.
#[test]
fn test_pack_absolute_position() {
    let out = compile_and_run(
        r#"<?php
echo bin2hex(pack("C2@1C", 1, 2, 3)), "|";
echo bin2hex(pack("C3@1C", 1, 2, 3, 4)), "|";
echo bin2hex(pack("C2@5C", 1, 2, 3)), "|";
echo bin2hex(pack("C2@0C", 1, 2, 3)), "|";
echo bin2hex(pack("C2@1@3C", 1, 2, 3)), "
";
"#,
    );
    assert_eq!(out, "0103|0104|010200000003|03|01000003
");
}

/// Large repeated formats accumulate fragments and join once, so the byte and hex paths stay
/// linear instead of copying the whole prefix on every value.
#[test]
fn test_pack_large_repeated_formats_stay_linear() {
    let out = compile_and_run(
        r#"<?php
$values = range(1, 50000);
$packed = pack("C*", ...$values);
echo strlen($packed), "|", bin2hex(substr($packed, 0, 3)), "|", bin2hex(substr($packed, -2)), "\n";
$hex = str_repeat("ab", 50000);
$bytes = pack("H*", $hex);
echo strlen($bytes), "|", bin2hex(substr($bytes, -2)), "\n";
"#,
    );
    assert_eq!(out, "50000|010203|4f50\n50000|abab\n");
}
