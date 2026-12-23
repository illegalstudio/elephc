//! Purpose:
//! Regression tests for runtime unpacks into variadic builtins that read one operand per value.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core variadic_builtin_spreads`.
//!
//! Key details:
//! - The unpacked tail used to reach `var_dump`, `debug_zval_dump` and the `printf` family as
//!   one array argument. Expected output is PHP's, except for `debug_zval_dump` counts.
//! - Every fixture also runs under heap debug and must end without live blocks.

use crate::support::*;

/// Runs `source` under heap debug, checks its stdout, and requires a clean leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap: {}",
        out.stderr
    );
}

/// Lists of one, two and several elements dump each element as its own argument.
#[test]
fn test_var_dump_spread_dumps_each_list_element() {
    assert_clean_output(
        r#"<?php $z = ["a"]; var_dump(...$z);"#,
        "string(1) \"a\"\n",
    );
    assert_clean_output(
        r#"<?php $z = ["a", 1]; var_dump(...$z);"#,
        "string(1) \"a\"\nint(1)\n",
    );
    assert_clean_output(
        r#"<?php $z = ["a", 1, 2.5, null, [1, 2], true]; var_dump(...$z);"#,
        "string(1) \"a\"\nint(1)\nfloat(2.5)\nNULL\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nbool(true)\n",
    );
}

/// Lists with one concrete element type keep that type for every dumped element.
#[test]
fn test_var_dump_spread_of_typed_lists() {
    assert_clean_output(
        r#"<?php
$i = [1, 2, 3]; var_dump(...$i);
$f = [1.5, 2.5]; var_dump(...$f);
$b = [true, false]; var_dump(...$b);
$s = ["x", "yy"]; var_dump(...$s);
$a = [[1], [2]]; var_dump(...$a);
"#,
        "int(1)\nint(2)\nint(3)\nfloat(1.5)\nfloat(2.5)\nbool(true)\nbool(false)\n\
         string(1) \"x\"\nstring(2) \"yy\"\n\
         array(1) {\n  [0]=>\n  int(1)\n}\narray(1) {\n  [0]=>\n  int(2)\n}\n",
    );
}

/// Prefix arguments, several unpacks, calls and declared `array` sources keep source order, and
/// every argument is evaluated before the first line is printed.
#[test]
fn test_var_dump_spread_sources_and_evaluation_order() {
    assert_clean_output(
        r#"<?php
function step(int $n): array { echo "eval$n\n"; return [$n]; }
function viaParam(array $z): void { \VAR_DUMP(...$z); }
var_dump("p", ...step(1), ...step(2));
viaParam(["q", 3]);
$sparse = [3 => "r", 9 => 4];
var_dump(...$sparse);
$dump = var_dump(...);
$pair = ["s", 5];
$dump(...$pair);
"#,
        "eval1\neval2\nstring(1) \"p\"\nint(1)\nint(2)\nstring(1) \"q\"\nint(3)\n\
         string(1) \"r\"\nint(4)\nstring(1) \"s\"\nint(5)\n",
    );
}

/// An empty unpack throws when it supplies the required argument and adds nothing otherwise.
#[test]
fn test_var_dump_spread_of_empty_list() {
    assert_clean_output(
        r#"<?php
$z = [1]; array_pop($z);
try { var_dump(...$z); } catch (ArgumentCountError $e) { echo get_class($e), "\n"; }
var_dump("x", ...$z);
"#,
        "ArgumentCountError\nstring(1) \"x\"\n",
    );
}

/// Unpacked temporaries stay alive for the whole dump and are destroyed once afterwards.
#[test]
fn test_var_dump_spread_releases_temporary_objects() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Dumped { public int $a = 1; public function __destruct() { echo "D\n"; } }
function makeDumped(): array { return [new Dumped, new Dumped]; }
var_dump(...makeDumped());
echo "end\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout.matches("object(Dumped)#").count(), 2, "{}", out.stdout);
    assert!(out.stdout.ends_with("}\nD\nD\nend\n"), "{}", out.stdout);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `debug_zval_dump` renders each unpacked element at the top level instead of inside an array.
#[test]
fn test_debug_zval_dump_spread_dumps_each_list_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php $z = ["a", 1, "b"]; debug_zval_dump(...$z);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    let lines = out.stdout.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3, "{}", out.stdout);
    assert!(lines[0].starts_with("string(1) \"a\" "), "{}", out.stdout);
    assert_eq!(lines[1], "int(1)");
    assert!(lines[2].starts_with("string(1) \"b\" "), "{}", out.stdout);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The formatters bind unpacked values to conversions, whether or not the format is unpacked too.
#[test]
fn test_printf_family_spread_formats_each_value() {
    assert_clean_output(
        r#"<?php
$z = ["a", 1.5];
echo sprintf("%s|%.2f\n", ...$z);
echo sprintf("%2\$s %1\$s %3\$d\n", "p", ...$z);
echo printf("%s %d\n", ...$z), "\n";
echo fprintf(STDOUT, "%s %05.1f\n", ...$z), "\n";
$one = [7];
echo sprintf("%d\n", ...$one);
$all = ["%s-%d\n", "b", 2];
echo sprintf(...$all);
printf(...$all);
fprintf(STDOUT, ...$all);
$format = sprintf(...);
echo $format("%s %s\n", ...$z);
"#,
        "a|1.50\na p 1\na 1\n4\na 001.5\n8\n7\nb-2\nb-2\nb-2\na 1.5\n",
    );
}

/// `vsprintf` releases a format string converted from a boxed list element.
#[test]
fn test_vsprintf_releases_converted_format() {
    assert_clean_output(
        r#"<?php $z = ["%s\n", 2]; echo vsprintf($z[0], [1]);"#,
        "1\n",
    );
}

/// A declared `array`, whose storage is known only at run time, can supply the format as well.
#[test]
fn test_printf_family_spread_binds_format_from_declared_array() {
    assert_clean_output(
        r#"<?php
function fmt(array $args): string { return sprintf(...$args); }
function show(array $args): int { return printf(...$args); }
function both(array $a, array $b): void {
    echo sprintf(...$a, ...$b);
    fprintf(STDOUT, "%s%s", ...$a, ...$b);
}
echo fmt(["%s-%d\n", "a", 1]);
echo fmt([3 => "%s+%d\n", 9 => "b", 4 => 2]);
echo show(["lit\n"]), "\n";
both(["%s\n"], ["c"]);
try { fmt([]); } catch (ArgumentCountError $e) { echo get_class($e), "\n"; }
"#,
        "a-1\nb+2\nlit\n4\nc\n%s\ncArgumentCountError\n",
    );
}

/// A later argument that replaces or mutates an earlier source does not change what was passed.
#[test]
fn test_variadic_builtin_spread_snapshots_each_argument() {
    assert_clean_output(
        r#"<?php
function mutate(array &$a): array { $a[0] = "changed"; return [9]; }
function show(int $n): void {
    $a = ["a$n"];
    var_dump(...$a, ...($a = ["b$n"]));
    printf("%s %s\n", ...$a, ...($a = ["c$n"]));
}
show(1);
$z = ["o", 1];
var_dump($z, ...mutate($z));
$y = ["p", 2];
printf("%s %d %d\n", ...$y, ...mutate($y));
"#,
        "string(2) \"a1\"\nstring(2) \"b1\"\nb1 c1\n\
         array(2) {\n  [0]=>\n  string(1) \"o\"\n  [1]=>\n  int(1)\n}\nint(9)\np 2 9\n",
    );
}

/// String keys of a run-time array name parameters: PHP's errors are raised, not swallowed.
#[test]
fn test_variadic_builtin_spread_checks_run_time_argument_names() {
    assert_clean_output(
        r#"<?php
function fmt(array $a): void {
    try { echo sprintf(...$a), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
function tail(array $a): void {
    try { echo sprintf("%s", ...$a), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
function dump(array $a, array $b): void {
    try { var_dump(...$a, ...$b); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
fmt(["format" => "ok"]);
fmt(["bogus" => "hello"]);
fmt(["x", "bogus" => "hello"]);
fmt(["x", "format" => "y"]);
tail(["bogus" => 1]);
tail(["format" => 1]);
tail([5 => "t"]);
dump(["value" => 1], [2]);
dump(["value" => 1], ["value" => 2]);
dump([1], ["bogus" => 2]);
dump([], ["bogus" => 2]);
"#,
        "ok\n\
         ArgumentCountError: sprintf() expects at least 1 argument, 0 given\n\
         ArgumentCountError: sprintf() does not accept unknown named parameters\n\
         Error: Named parameter $format overwrites previous argument\n\
         ArgumentCountError: sprintf() does not accept unknown named parameters\n\
         Error: Named parameter $format overwrites previous argument\n\
         t\n\
         int(1)\nint(2)\n\
         Error: Named parameter $value overwrites previous argument\n\
         ArgumentCountError: var_dump() does not accept unknown named parameters\n\
         ArgumentCountError: var_dump() expects at least 1 argument, 0 given\n",
    );
}

/// Unpacking a value that is not iterable throws the `TypeError` PHP uses for calls.
#[test]
fn test_variadic_builtin_spread_rejects_non_iterable_source() {
    assert_clean_output(
        r#"<?php
function dump(mixed $v): void {
    try { var_dump(...$v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function fmt(mixed $v): void {
    try { echo sprintf(...$v), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
dump([1]);
dump(5);
dump(null);
fmt(["ok"]);
fmt("text");
fmt(null);
"#,
        "int(1)\n\
         Only arrays and Traversables can be unpacked, int given\n\
         Only arrays and Traversables can be unpacked, null given\n\
         ok\n\
         Only arrays and Traversables can be unpacked, string given\n\
         Only arrays and Traversables can be unpacked, null given\n",
    );
}

/// An invalid unpack throws before a later argument is evaluated; an arity error does not.
#[test]
fn test_variadic_builtin_spread_stops_at_invalid_unpack() {
    assert_clean_output(
        r#"<?php
function later(string $name): array { echo "<", $name, ">"; return ["value" => 1]; }
function dump(mixed $a, string $name): void {
    try { var_dump(...$a, ...later($name)); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
function fmt(array $a, string $name): void {
    try { echo sprintf(...$a, ...later($name)); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
dump(["value" => 1, 0 => 2], "a");
dump([1, "value" => 2], "b");
dump(5, "c");
dump([1], "d");
fmt(["format" => "x", 0 => 2], "e");
fmt([], "f");
"#,
        "Cannot use positional argument after named argument during unpacking\n\
         Named parameter $value overwrites previous argument\n\
         Only arrays and Traversables can be unpacked, int given\n\
         <d>Named parameter $value overwrites previous argument\n\
         Cannot use positional argument after named argument during unpacking\n\
         <f>sprintf() expects at least 1 argument, 0 given\n",
    );
}

/// An iterator source binds int and string keys; any other key type throws before the call.
#[test]
fn test_variadic_builtin_spread_checks_iterator_key_types() {
    assert_clean_output(
        r#"<?php
class Pairs implements Iterator {
    private int $i = 0;
    public function __construct(private array $keys, private array $values) {}
    public function current(): mixed { return $this->values[$this->i]; }
    public function key(): mixed { return $this->keys[$this->i]; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < count($this->values); }
}
function dump(mixed $source): void {
    try { var_dump(...$source); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
function fmt(mixed $source): void {
    try { echo sprintf(...$source), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
dump(new Pairs([3, 3], ["a", 1]));
dump(new Pairs(["value"], ["b"]));
dump(new Pairs([1.5], ["c"]));
dump(new Pairs([0, null], ["d", "e"]));
fmt(new Pairs([0, 0], ["%s!", "f"]));
fmt(new Pairs([true], ["g"]));
"#,
        "string(1) \"a\"\n\
         int(1)\n\
         string(1) \"b\"\n\
         Keys must be of type int|string during argument unpacking\n\
         Keys must be of type int|string during argument unpacking\n\
         f!\n\
         Keys must be of type int|string during argument unpacking\n",
    );
}

/// A source destructor that throws runs right after its unpack and leaks no bound value.
#[test]
fn test_variadic_builtin_spread_survives_throwing_source_destructor() {
    assert_clean_output(
        r#"<?php
class Noisy implements Iterator {
    private int $i = 0;
    public function __construct(private array $values) {}
    public function current(): mixed { return $this->values[$this->i]; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < count($this->values); }
    public function __destruct() { throw new Exception("destroyed"); }
}
function make(int $n): mixed { return new Noisy(["%s-$n", [$n]]); }
function later(): array { echo "<later>"; return [1]; }
for ($i = 0; $i < 3; $i++) {
    try { var_dump("x$i", ...make($i), ...later()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
    try { echo sprintf(...make($i)), "\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
"#,
        "destroyed\n\
         destroyed\n\
         destroyed\n\
         destroyed\n\
         destroyed\n\
         destroyed\n",
    );
}
