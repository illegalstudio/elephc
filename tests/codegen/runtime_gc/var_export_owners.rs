//! Purpose:
//! Verifies that `var_export()` and the formatting builtins under it release every operand.
//!
//! Called from:
//! - The executable codegen test binary's runtime ownership tests.
//!
//! Key details:
//! - `sprintf()` and `date()` results never alias an argument, so owned format and value
//!   operands are released right after the call.
//! - The literal `"%s"` shortcut must return a copy, or that release would free its result.
//! - Enum cases are process-lifetime singletons and count as live blocks, so they are not
//!   part of the clean-heap assertions.

use crate::support::{compile_and_run_with_heap_debug, without_ir_opt};

/// Compiles and runs `source`, asserting its stdout and a clean heap at exit.
fn assert_clean(source: &str, expected: &str) {
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Exporting a float inside an array releases the format string of every precision probe.
#[test]
fn test_var_export_float_in_array_releases_probe_formats() {
    assert_clean(
        "<?php $a = [1.5]; $s = var_export($a, true); echo strlen($s);",
        "21",
    );
}

/// Scalars of every type, and floats of every layout, leave no block behind.
#[test]
fn test_var_export_scalars_release_intermediates() {
    assert_clean(
        r#"<?php
$values = [1, -2.5, 0.1, 1e100, 1.0E-7, 100.0, -0.0, NAN, -INF, true, null, "it's"];
foreach ($values as $value) { echo var_export($value, true), '|'; }
var_export(1.5);
"#,
        "1|-2.5|0.1|1.0E+100|1.0E-7|100.0|-0.0|NAN|-INF|true|NULL|'it\\'s'|1.5",
    );
}

/// Nested arrays and object properties holding floats release their recursive renderings.
#[test]
fn test_var_export_nested_arrays_and_objects_release_intermediates() {
    assert_clean(
        r#"<?php
class ExportedPoint { public $x = 0.5; public $tags = ['k' => [2.25, null]]; }
$bag = new stdClass();
$bag->ratio = 0.1;
$total = 0;
for ($i = 0; $i < 3; $i++) {
    $total += strlen(var_export([[1.5, ['deep' => 2.5]], new ExportedPoint(), $bag], true)) > 0 ? 1 : 0;
}
echo $total, var_export($bag, true);
"#,
        "3(object) array(\n   'ratio' => 0.1,\n)",
    );
}

/// `DateTime` exports go through `date()`, whose persisted format operand must be released.
#[test]
fn test_var_export_datetime_releases_date_formats() {
    assert_clean(
        r#"<?php
$date = new DateTime('2020-01-02 03:04:05 UTC');
$text = var_export($date, true);
echo str_contains($text, "'date' => '2020-01-02 03:04:05.000000'") ? 'ok' : $text;
echo '|', $date->format('Y'), '|', gmdate(str_repeat('Y', $argc), 0);
"#,
        "ok|2020|1970",
    );
}

/// Owned format and value operands of `sprintf()` and `vsprintf()` are released after the call.
#[test]
fn test_sprintf_releases_owned_operands() {
    assert_clean(
        r#"<?php
$formats = ['%d', '<%d>'];
$x = str_repeat('x', $argc);
$y = str_repeat('y', $argc);
echo sprintf($formats[$argc], 5), '|', sprintf('%s%s', $x, $y), '|', vsprintf($formats[$argc], [7]);
"#,
        "<5>|xy|<7>",
    );
}

/// A normalized `(string)` argument is released once, not again with the call's result.
///
/// The result copy can reuse the argument's block, so a second release frees the saved string
/// and the following allocations overwrite it. Both optimizer modes are covered because the
/// optimizer can remove the cast copy.
#[test]
fn test_normalized_string_arguments_are_released_once() {
    let source = r#"<?php
function text(int $n): string { return str_repeat('ab', $n); }
function hashed(int $n): string {
    $saved = md5((string)text($n));
    $a = str_repeat('A', 32); $b = str_repeat('B', 32); $c = str_repeat('C', 32);
    return $saved . strlen($a . $b . $c);
}
function formatted(int $n): string {
    $saved = sprintf('%s-0123456789-0123456789-012345', (string)text($n));
    $a = str_repeat('A', 32); $b = str_repeat('B', 32); $c = str_repeat('C', 32);
    return $saved . strlen($a . $b . $c);
}
function shortcut(int $n): string {
    $saved = sprintf('%s', (string)text($n));
    $a = str_repeat('A', 2); $b = str_repeat('B', 2); $c = str_repeat('C', 2);
    return $saved . $a . $b . $c;
}
function vformatted(int $n): string {
    $saved = vsprintf((string)text($n), [1]);
    $a = str_repeat('A', 2); $b = str_repeat('B', 2); $c = str_repeat('C', 2);
    return $saved . $a . $b . $c;
}
echo hashed($argc), '|', formatted($argc), '|', shortcut($argc), '|', vformatted($argc), '|';
$map = ['ab' => str_repeat('v', $argc + 2)];
$sprintf = $map[sprintf('%s', (string)text($argc))];
$lower = $map[strtolower((string)text($argc))];
$after = str_repeat('Q', 3);
echo $sprintf, $lower, $after;
"#;
    let expected = concat!(
        "187ef4436122d1cc2f40dc2b92f0eba096|",
        "ab-0123456789-0123456789-01234596|abAABBCC|abAABBCC|vvvvvvQQQ",
    );
    assert_clean(source, expected);
    without_ir_opt(|| assert_clean(source, expected));
}

/// `date()` releases an owned format as well as the copy it keeps across the timestamp.
#[test]
fn test_date_releases_owned_format() {
    assert_clean(
        r#"<?php
function format(int $n): string { return str_repeat('Y', $n); }
$map = ['f' => format($argc)];
echo date(format($argc), 0), date((string)format($argc), 0), date($map['f'], 0);
$local = format($argc);
echo date($local, (int)($local = '0')), $local, date('Y' . $local, 0);
"#,
        "1970197019701970019700",
    );
}

/// The literal `"%s"` shortcut hands back a copy that outlives, and does not free, its operand.
#[test]
fn test_sprintf_single_string_shortcut_detaches_its_operand() {
    assert_clean(
        r#"<?php
function detach(string $value): string { return sprintf('%s', $value); }
$source = str_repeat('ab', $argc);
$copy = sprintf('%s', $source);
$source .= '!';
echo $copy, '|', sprintf('%s', $source), '|', $source, '|', detach($source), '|';
echo sprintf('%s', str_repeat('cd', $argc)), '|', detach(''), '|';
$large = str_repeat('z', 70000 * $argc);
for ($i = 0; $i < 4; $i++) { $copy = sprintf('%s', $large); }
echo strlen($copy), $copy === $large ? 'same' : 'different';
"#,
        "ab|ab!|ab!|ab!|cd||70000same",
    );
}
