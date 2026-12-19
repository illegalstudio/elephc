//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of the element type an array
//! literal stamps on a builtin call, covering array-returning and bool-returning builtins in both
//! the indexed and the associative literal, and the key type an associative literal stamps for
//! a key computed by a user call, closure, variable, or parameter.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

/// An int-returning closure uses the closure ABI and must retain its array result in a literal.
#[test]
fn test_indexed_literal_of_closure_array_map_result() {
    let out = compile_and_run(r#"<?php
$outer = [array_map(fn(int $value): int => $value + 1, [1, 2, 3])];
echo count($outer[0]), ':', $outer[0][0], ',', $outer[0][1], ',', $outer[0][2];
"#);
    assert_eq!(out, "3:2,3,4");
}

/// Associative literal insertion must keep the mapped array, not a scalar cast of its box.
#[test]
fn test_assoc_literal_of_closure_array_map_result() {
    let out = compile_and_run(r#"<?php
$outer = ['values' => array_map(fn(int $value): int => $value * 2, [2, 3])];
echo count($outer['values']), ':', $outer['values'][0], ',', $outer['values'][1];
"#);
    assert_eq!(out, "2:4,6");
}

/// Keeps an `array_map()` result as an array inside an indexed literal.
#[test]
fn test_indexed_literal_of_array_map_result() {
    let out = compile_and_run(
        r#"<?php
function suffix(string $value): string { return $value . '!'; }
$outer = [array_map('suffix', ['ab', 'cd'])];
echo count($outer[0]), ':', $outer[0][0], ',', $outer[0][1];
"#,
    );
    assert_eq!(out, "2:ab!,cd!");
}

/// Keeps the same `array_map()` result as an associative literal value.
#[test]
fn test_assoc_literal_of_array_map_result() {
    let out = compile_and_run(
        r#"<?php
function suffix(string $value): string { return $value . '!'; }
$outer = ['values' => array_map('suffix', ['xy', 'z'])];
echo count($outer['values']), ':', $outer['values'][0], ',', $outer['values'][1];
"#,
    );
    assert_eq!(out, "2:xy!,z!");
}

/// Pins issue #1096's own repro: two `array_slice()` calls in an indexed literal stay arrays.
///
/// The element type came from `infer_expr_type_syntactic`, whose builtin allowlist does not
/// name `array_slice`, so it answered `Int`; the literal was stamped `array<int>` and lowering
/// cast each element to match. `(int)` of a non-empty array is `1`, so both elements read back
/// as `int(1)` with no warning.
#[test]
fn test_indexed_literal_of_array_returning_builtins_keeps_the_arrays() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4, 5];
$c = [array_slice($a, 0, 2), array_slice($a, 2)];
echo count($c[0]), count($c[1]), "|", $c[0][0], $c[0][1], "|", $c[1][0], $c[1][1], $c[1][2];
"#,
    );
    assert_eq!(out, "23|12|345");
}

/// A single array-returning builtin, with no second element to widen the merge and hide it.
///
/// The elements are read by index and by `foreach` rather than through `implode()`, which answers
/// empty for an array of unboxed integers reached through a `Mixed` element — a pre-existing gap
/// that has nothing to do with the stamp (`$c = [$a, "x"]; implode(",", $c[0])` and
/// `function pick(): mixed { return [1, 2, 3]; } implode(",", pick())` both answer empty on
/// stock main). The `explode()` test below imploded a STRING array, which is the half that works.
#[test]
fn test_indexed_literal_of_one_array_returning_builtin() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
$c = [array_values($a)];
$sum = 0;
foreach ($c[0] as $v) { $sum = $sum + $v; }
echo count($c[0]), ":", $c[0][0], $c[0][2], ":", $sum;
"#,
    );
    assert_eq!(out, "3:13:6");
}

/// `explode()` is in neither function map either, and its result is a `string` array rather
/// than an `int` one -- the cast reached it the same way.
#[test]
fn test_indexed_literal_of_an_explode_result() {
    let out = compile_and_run(
        r#"<?php
$c = [explode(",", "a,b,c")];
echo implode("|", $c[0]);
"#,
    );
    assert_eq!(out, "a|b|c");
}

/// The associative twin of the same arm: the value type of `["k" => array_slice(...)]`.
#[test]
fn test_assoc_literal_value_from_an_array_returning_builtin() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
$c = ["k" => array_slice($a, 0, 2)];
echo count($c["k"]), ":", $c["k"][0], $c["k"][1];
"#,
    );
    assert_eq!(out, "2:12");
}

/// A `bool`-returning builtin took the same `Int` fallback, and `(int)true` is `1` -- so the
/// element came back as `int(1)` rather than `bool(true)`. Unlike the array case nothing
/// downstream refuses it, so this one was silent all the way to the output.
#[test]
fn test_indexed_literal_of_a_bool_returning_builtin_stays_bool() {
    let out = compile_and_run(
        r#"<?php
$c = [in_array(1, [1, 2]), str_contains("abc", "z"), is_array([1])];
var_dump($c[0], $c[1], $c[2]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(true)\n");
}

/// The associative twin of the bool case.
#[test]
fn test_assoc_literal_of_a_bool_returning_builtin_stays_bool() {
    let out = compile_and_run(
        r#"<?php
$c = ["yes" => array_key_exists("a", ["a" => 1]), "no" => array_key_exists("z", ["a" => 1])];
var_dump($c["yes"], $c["no"]);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\n");
}

/// A `foreach` over such a literal bound `int(1)` as the value, so the loop body saw scalars
/// where PHP sees arrays.
///
/// The elements are read by index rather than through `implode()`, which segfaults on a `foreach`
/// value bound from ANY nested array literal — `foreach ([[1, 2], [3, 4]] as $p) implode(",", $p)`
/// crashes with no builtin call anywhere in it. That is #1081, whose report blames
/// `array_chunk()`; it is not about `array_chunk()`. Unrelated to the element type, and not
/// something this fix makes better or worse.
#[test]
fn test_foreach_over_a_literal_of_builtin_arrays() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3, 4];
foreach ([array_slice($a, 0, 2), array_slice($a, 2)] as $part) {
    echo count($part), ":", $part[0], $part[1], ";";
}
"#,
    );
    assert_eq!(out, "2:12;2:34;");
}

/// The control the bug never touched: a USER function returning `array` is found in
/// `ctx.functions` before the syntactic fallback is reached, so its literal was always right.
/// Pinned so a future change to the builtin arm cannot quietly take this path with it.
#[test]
fn test_user_function_element_is_unchanged() {
    let out = compile_and_run(
        r#"<?php
function mk(int $n): array { return [$n, $n + 1]; }
$c = [mk(1), mk(5)];
echo count($c[0]), count($c[1]), "|", $c[0][0], $c[1][0];
"#,
    );
    assert_eq!(out, "22|15");
}

/// The associative literal path must use the same caller-visible widened return type as indexed
/// literals when an untyped parameter makes an inferred array's elements dynamic.
#[test]
fn test_assoc_literal_of_untyped_user_array_return_stores_mixed_elements() {
    let out = compile_and_run(
        r#"<?php
function values($value) { return [$value]; }
$literal = ["items" => values("x")];
var_dump($literal["items"][0]);
"#,
    );
    assert_eq!(out, "string(1) \"x\"\n");
}

/// The other control: a builtin the syntactic allowlist DOES name keeps answering from it, so
/// the new lookup cannot be the thing that makes these work.
#[test]
fn test_allowlisted_builtin_elements_are_unchanged() {
    let out = compile_and_run(
        r#"<?php
$c = [strtoupper("ab"), strtolower("CD")];
$n = [count([1, 2, 3]), strlen("abcd")];
$f = [sqrt(4.0)];
echo $c[0], $c[1], "|", $n[0], $n[1], "|", $f[0];
"#,
    );
    assert_eq!(out, "ABcd|34|2");
}

/// A literal holding a method call on a receiver of no single class (a `foreach` element of
/// an untyped array) takes the type the call returns: the signature every declaring class
/// shares, `Component` here. The literal typer read the syntactic `int`, and the backend refused
/// it with "int cast for PHP type Object(\"Component\")".
#[test]
fn test_literal_element_from_a_dynamic_receiver_call_takes_the_shared_return_type() {
    let out = compile_and_run(
        r#"<?php
interface Component { public function render(): string; }
final class Html implements Component
{
    public function __construct(private string $m) {}
    public function render(): string { return $this->m; }
}
interface Block { public function component(string $path): Component; }
final class Nav implements Block
{
    public function component(string $path): Component { return new Html("<nav>" . $path); }
}
final class Foot implements Block
{
    public function component(string $path): Component { return new Html("<foot>" . $path); }
}
function render(array $blocks): string
{
    $out = "";
    foreach ($blocks as $block) {
        $list = [$block->component("/x"), $block->component("/y")];
        $keyed = ["a" => $block->component("/z")];
        $out .= count($list) . ":" . $list[0]->render() . $list[1]->render() . $keyed["a"]->render() . "|";
    }
    return $out;
}
echo render([new Nav(), new Foot()]), "\n";
"#,
    );
    assert_eq!(out, "2:<nav>/x<nav>/y<nav>/z|2:<foot>/x<foot>/y<foot>/z|\n");
}

/// An associative-literal key from a user call, method, closure, variable, or parameter must
/// stamp a `mixed` key slot: the syntactic `int` guess made `array_keys()` print each string
/// key's pointer as an integer. Expected output is PHP 8.5's.
#[test]
fn test_assoc_literal_user_call_keys_keep_string_keys() {
    let out = compile_and_run(r#"<?php
function untyped_key($id) { return "user$id"; }
function union_key($id) { if ($id > 0) { return "user$id"; } return $id; }
function string_key($id): string { return "user$id"; }
class KeySource {
    public function method_key($i) { return "m$i"; }
    public static function static_key($i): string { return "s$i"; }
}
function param_key(string $name) { return [$name => 1]; }
$source = new KeySource();
$closure = function ($i) { return "c$i"; };
$arrow = fn($i): string => "a$i";
$local = "var";
echo json_encode(array_keys([untyped_key(1) => 1])), "\n";
echo json_encode(array_keys([union_key(1) => 1])), "\n";
echo json_encode(array_keys([string_key(1) => 1])), "\n";
echo json_encode(array_keys([strtoupper("k") => 1])), "\n";
echo json_encode(array_keys([$source->method_key(2) => 2])), "\n";
echo json_encode(array_keys([KeySource::static_key(3) => 3])), "\n";
echo json_encode(array_keys([$closure(4) => 4])), "\n";
echo json_encode(array_keys([$arrow(5) => 5])), "\n";
echo json_encode(array_keys([$local => 6])), "\n";
echo json_encode(array_keys(param_key("param"))), "\n";
$keys = array_keys([untyped_key(7) => 7, "lit" => 8, 9 => 9]);
foreach ($keys as $key) { echo gettype($key), ":", $key, ";"; }
echo "\n";
"#);
    assert_eq!(out, r#"["user1"]
["user1"]
["user1"]
["K"]
["m2"]
["s3"]
["c4"]
["a5"]
["var"]
["param"]
string:user7;string:lit;integer:9;
"#);
}

/// Nullable, union, mixed, int, float, bool, null and numeric-string call keys normalize the
/// way PHP 8.5 does (null to "", true to 1, "5" to 5, "05" stays a string).
#[test]
fn test_assoc_literal_scalar_call_keys_normalize_like_php() {
    let out = compile_and_run(r#"<?php
function nullable_key(int $i): ?string { return $i > 0 ? "n$i" : null; }
function union_key(int $i): string|int { return $i > 0 ? "u$i" : $i; }
function mixed_key(int $i): mixed { return $i == 1 ? "m" : 9; }
function untyped_int($x) { return $x * 2; }
function typed_int(int $x): int { return $x + 1; }
function float_key(): float { return 2.0; }
function true_key(): bool { return true; }
function false_key(): bool { return false; }
function null_key() { return null; }
function numeric_key() { return "5"; }
function padded_key(): string { return "05"; }
echo json_encode(array_keys([nullable_key(1) => 1, nullable_key(0) => 2])), "\n";
echo json_encode(array_keys([union_key(1) => 1, union_key(-2) => 2])), "\n";
echo json_encode(array_keys([mixed_key(1) => 1, mixed_key(2) => 2])), "\n";
echo json_encode(array_keys([untyped_int(3) => 1, typed_int(4) => 2])), "\n";
echo json_encode(array_keys([float_key() => 1, true_key() => 2, false_key() => 3])), "\n";
echo json_encode(array_keys([null_key() => 1])), "\n";
echo json_encode(array_keys([numeric_key() => 1, padded_key() => 2])), "\n";
"#);
    assert_eq!(out, r#"["n1",""]
["u1",-2]
["m",9]
[6,5]
[2,1,0]
[""]
[5,"05"]
"#);
}

/// A closure that returns a call-keyed literal, a nested literal, and a spread beside a call
/// key all keep their string keys through `array_keys()`.
#[test]
fn test_assoc_literal_call_keys_in_closure_returns_and_nested_literals() {
    let out = compile_and_run(r#"<?php
function tag($i) { return "k$i"; }
$arrow = fn($i) => [tag($i) => 1];
$closure = function ($i) { return [tag($i) => 2]; };
$typed = fn(string $name) => [$name => 3];
echo json_encode(array_keys($arrow(1))), "\n";
echo json_encode(array_keys($closure(2))), "\n";
echo json_encode(array_keys($typed("param"))), "\n";
$outer = ["outer" => [tag(4) => 4]];
echo json_encode(array_keys($outer["outer"])), "\n";
$list = [[tag(5) => 5]];
echo json_encode(array_keys($list[0])), "\n";
$source = ["p" => 1];
echo json_encode(array_keys([...$source, tag(6) => 6])), "\n";
"#);
    assert_eq!(out, r#"["k1"]
["k2"]
["param"]
["k4"]
["k5"]
["p","k6"]
"#);
}

/// The string keys built from user calls are released: heap debug reports no leak.
#[test]
fn test_assoc_literal_user_call_keys_release_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function untyped_key($id) { return "user$id"; }
function union_key($id) { if ($id > 0) { return "user$id"; } return $id; }
function string_key($id): string { return "user$id"; }
class KeySource {
    public function method_key($i) { return "m$i"; }
    public static function static_key($i): string { return "s$i"; }
}
function param_key(string $name) { return [$name => 1]; }
$source = new KeySource();
$closure = function ($i) { return "c$i"; };
$arrow = fn($i): string => "a$i";
$local = "var";
echo json_encode(array_keys([untyped_key(1) => 1])), "\n";
echo json_encode(array_keys([union_key(1) => 1])), "\n";
echo json_encode(array_keys([string_key(1) => 1])), "\n";
echo json_encode(array_keys([strtoupper("k") => 1])), "\n";
echo json_encode(array_keys([$source->method_key(2) => 2])), "\n";
echo json_encode(array_keys([KeySource::static_key(3) => 3])), "\n";
echo json_encode(array_keys([$closure(4) => 4])), "\n";
echo json_encode(array_keys([$arrow(5) => 5])), "\n";
echo json_encode(array_keys([$local => 6])), "\n";
echo json_encode(array_keys(param_key("param"))), "\n";
$keys = array_keys([untyped_key(7) => 7, "lit" => 8, 9 => 9]);
foreach ($keys as $key) { echo gettype($key), ":", $key, ";"; }
echo "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"["user1"]
["user1"]
["user1"]
["K"]
["m2"]
["s3"]
["c4"]
["a5"]
["var"]
["param"]
string:user7;string:lit;integer:9;
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Backed-enum `->value` and `->name` keys are strings; the key slot must not be `int`.
///
/// Stdout only: every program that touches an enum case currently reports the case singletons
/// as live blocks under heap debug, on main as well.
#[test]
fn test_assoc_literal_enum_member_keys_keep_string_keys() {
    let out = compile_and_run(r#"<?php
enum Suit: string { case H = 'hearts'; case S = 'spades'; }
echo json_encode(array_keys([Suit::H->value => 1])), "\n";
echo json_encode(array_keys([Suit::S->name => 1])), "\n";
"#);
    assert_eq!(out, r#"["hearts"]
["S"]
"#);
}

/// Element, suppressed-call, static-property and chained-property keys have no
/// proven int type, so the literal keeps a `mixed` key slot. Before, these took the syntactic
/// `int` fallback and `array_keys()` printed pointers. Expected output is PHP 8.5's.
#[test]
fn test_assoc_literal_unresolved_keys_keep_string_keys() {
    let out = compile_and_run(ASSOC_UNRESOLVED_KEYS);
    assert_eq!(out, ASSOC_UNRESOLVED_KEYS_PHP);
}

/// The unresolved-key literal releases every key string: heap debug reports no leak.
#[test]
fn test_assoc_literal_unresolved_keys_release_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(ASSOC_UNRESOLVED_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, ASSOC_UNRESOLVED_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A closure's predicted return type uses the same proven-key rule as its body: element,
/// static-property and suppressed-call keys stay strings, and a `$i++` counter key stays int.
#[test]
fn test_closure_return_literal_unresolved_keys_keep_string_keys() {
    let out = compile_and_run(CLOSURE_UNRESOLVED_KEYS);
    assert_eq!(out, CLOSURE_UNRESOLVED_KEYS_PHP);
}

/// The closure-returned unresolved-key literals release every key string under heap debug.
#[test]
fn test_closure_return_literal_unresolved_keys_release_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(CLOSURE_UNRESOLVED_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, CLOSURE_UNRESOLVED_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Associative literal keyed by an element, `@` call, static property and property chain; none
/// of these key types is proven by metadata.
const ASSOC_UNRESOLVED_KEYS: &str = r#"<?php
function tag(int $i): string { return "k$i"; }
function rows(): array { return [['name' => 'ann'], ['name' => 'bob']]; }
class Node {
    public string $n = "pn";
    public ?Node $next = null;
    public static string $sn = "stat";
}
$rows = rows();
echo json_encode(array_keys([$rows[0]['name'] => 1, $rows[1]['name'] => 2])), "\n";
echo json_encode(array_keys([rows()[0]['name'] => 1])), "\n";
echo json_encode(array_keys([@tag(3) => 1])), "\n";
echo json_encode(array_keys([Node::$sn => 1])), "\n";
$p = new Node();
$p->next = new Node();
$p->next->n = "nx";
echo json_encode(array_keys([$p->next->n => 1])), "\n";
"#;

/// PHP 8.5 output for [`ASSOC_UNRESOLVED_KEYS`].
const ASSOC_UNRESOLVED_KEYS_PHP: &str = r#"["ann","bob"]
["ann"]
["k3"]
["stat"]
["nx"]
"#;

/// Closures returning literals keyed by a parameter element, a static property, an `@` call,
/// and a `$i++` loop counter.
const CLOSURE_UNRESOLVED_KEYS: &str = r#"<?php
function tag(int $i): string { return "k$i"; }
class Holder { public static string $sn = "stat"; }
$element = fn($arr) => [$arr[0] => 1];
echo json_encode(array_keys($element(['s1', 's2']))), "\n";
$static = fn() => [Holder::$sn => 1];
echo json_encode(array_keys($static())), "\n";
$suppressed = fn(int $x) => [@tag($x) => 1];
echo json_encode(array_keys($suppressed(2))), "\n";
$counter = function () {
    $keys = [];
    for ($i = 0; $i < 3; $i++) {
        $keys += [$i => $i * 10];
    }
    return $keys;
};
echo json_encode($counter()), "\n";
"#;

/// PHP 8.5 output for [`CLOSURE_UNRESOLVED_KEYS`].
const CLOSURE_UNRESOLVED_KEYS_PHP: &str = r#"["s1"]
["stat"]
["k2"]
[0,10,20]
"#;

/// Int-like keys the checker trusts (an element read, `$i++`, an assignment, a ternary) keep the
/// literal's int key slot in both the checker and EIR, so key builtins checked against it compile;
/// a `?int` or `@`-suppressed missing-element key is `null` at run time and becomes `""`.
#[test]
fn test_assoc_literal_int_like_keys_agree_with_key_builtins() {
    let out = compile_and_run(ASSOC_INT_LIKE_KEYS);
    assert_eq!(out, ASSOC_INT_LIKE_KEYS_PHP);
}

/// The int-like-key literal and its builtin results release cleanly under heap debug.
#[test]
fn test_assoc_literal_int_like_keys_agree_with_key_builtins_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(ASSOC_INT_LIKE_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, ASSOC_INT_LIKE_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Literal keyed by int-like expressions, read through every key builtin.
const ASSOC_INT_LIKE_KEYS: &str = r#"<?php
function pick(int $i): int { return $i; }
function nullable_key(?int $i = null) { return [$i => 1]; }
$ids = [30, 10];
$i = 3;
$c = pick(1) > 0;
$m = [$ids[0] => "a", $i++ => "b", ($j = 4) => "c", ($c ? 10 : 20) => "d"];
$other = [10 => 1, 30 => 2];
echo json_encode(array_intersect_key($m, $other)), "\n";
echo json_encode(array_diff_key($m, $other)), "\n";
$u = $m;
uksort($u, fn($a, $b) => $a <=> $b);
echo json_encode($u), "\n";
$k = $m;
krsort($k);
echo json_encode($k), "\n";
echo json_encode(array_flip($m)), "\n";
echo json_encode(array_search("c", $m)), "\n";
echo json_encode(array_keys($m)), "\n";
echo json_encode(array_keys(nullable_key())), ";", json_encode(array_keys(nullable_key(5))), "\n";
$pair = [1, 2];
echo json_encode(array_keys([@$pair[5] => "x"])), "\n";
"#;

/// PHP 8.5 stdout for [`ASSOC_INT_LIKE_KEYS`]; the null-offset deprecations go to stderr.
const ASSOC_INT_LIKE_KEYS_PHP: &str = r#"{"30":"a","10":"d"}
{"3":"b","4":"c"}
{"3":"b","4":"c","10":"d","30":"a"}
{"30":"a","10":"d","4":"c","3":"b"}
{"a":30,"b":3,"c":4,"d":10}
4
[30,3,4,10]
[""];[5]
[""]
"#;

/// A local that `eval()` rebinds keeps its run-time type as a literal key: an int seed that eval
/// turns into a string stays a string key, and an eval-created local is a string key too.
#[test]
fn test_assoc_literal_keys_after_eval_follow_rebound_locals() {
    let out = compile_and_run(ASSOC_EVAL_REBOUND_KEYS);
    assert_eq!(out, ASSOC_EVAL_REBOUND_KEYS_PHP);
}

/// The eval-rebound key literals release cleanly under heap debug.
#[test]
fn test_assoc_literal_keys_after_eval_follow_rebound_locals_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(ASSOC_EVAL_REBOUND_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, ASSOC_EVAL_REBOUND_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Literals keyed by locals that `eval()` rebinds or creates.
const ASSOC_EVAL_REBOUND_KEYS: &str = r#"<?php
$k = 1;
eval('$k = "fromeval";');
echo json_encode(array_keys([$k => 1])), "\n";
eval('$z = "zz";');
echo json_encode(array_keys([$z => 1])), "\n";
$n = 2;
eval('$n = $n + 5;');
echo json_encode(array_keys([$n => 1])), "\n";
"#;

/// PHP 8.5 output for [`ASSOC_EVAL_REBOUND_KEYS`].
const ASSOC_EVAL_REBOUND_KEYS_PHP: &str = r#"["fromeval"]
["zz"]
[7]
"#;

/// A closure's returned literal carries the checker's key type for that literal, so its
/// int-like element keys feed `array_intersect_key()`/`uksort()`, a `?int` parameter key reads
/// back as `""`, and a key from a capturing closure call stays a string.
#[test]
fn test_closure_return_literal_keys_agree_with_key_builtins() {
    let out = compile_and_run(CLOSURE_INT_LIKE_KEYS);
    assert_eq!(out, CLOSURE_INT_LIKE_KEYS_PHP);
}

/// The closure-returned literals release cleanly under heap debug.
#[test]
fn test_closure_return_literal_keys_agree_with_key_builtins_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(CLOSURE_INT_LIKE_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, CLOSURE_INT_LIKE_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Closures returning literals keyed by element reads, a nullable parameter and a call.
const CLOSURE_INT_LIKE_KEYS: &str = r#"<?php
$ids = [30, 10];
$make = function () use ($ids) { return [$ids[0] => "a", $ids[1] => "b"]; };
echo json_encode(array_intersect_key($make(), [10 => 1])), "\n";
$nullable = fn(?int $i) => [$i => 1];
echo json_encode(array_keys($nullable(null))), ";", json_encode(array_keys($nullable(4))), "\n";
$tag = fn($i) => "t$i";
$named = fn($i) => [$tag($i) => $i];
echo json_encode(array_keys($named(2))), "\n";
$u = $make();
uksort($u, fn($a, $b) => $a <=> $b);
echo json_encode($u), "\n";
"#;

/// PHP 8.5 stdout for [`CLOSURE_INT_LIKE_KEYS`]; the null-offset deprecation goes to stderr.
const CLOSURE_INT_LIKE_KEYS_PHP: &str = r#"{"10":"b"}
[""];[4]
["t2"]
{"10":"b","30":"a"}
"#;

/// A closure's predicted return key slot is the checker's recorded one, not its own leaf typing:
/// an untyped, overridable method key is `Mixed` to the checker, so a prediction of `int` from
/// the method body made `array_intersect_key()` reject the call's result as mistyped.
#[test]
fn test_closure_return_literal_method_key_matches_checked_key_slot() {
    let out = compile_and_run(CLOSURE_METHOD_KEYS);
    assert_eq!(out, CLOSURE_METHOD_KEYS_PHP);
}

/// The closure-returned method-key literals release cleanly under heap debug.
#[test]
fn test_closure_return_literal_method_key_matches_checked_key_slot_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(CLOSURE_METHOD_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, CLOSURE_METHOD_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Arrow functions returning literals keyed by an untyped method call and an element read.
const CLOSURE_METHOD_KEYS: &str = r#"<?php
class P { public function k() { return 4; } }
$f = fn(P $o) => [$o->k() => "v"];
echo json_encode(array_keys($f(new P()))), "\n";
echo json_encode(array_intersect_key($f(new P()), [4 => 1])), "\n";
$u = $f(new P());
uksort($u, fn($a, $b) => $a <=> $b);
echo json_encode($u), "\n";
$g = fn(array $ids) => [$ids[0] => "x"];
$w = $g([9]);
uksort($w, fn($a, $b) => $a <=> $b);
echo json_encode($w), "\n";
"#;

/// PHP 8.5 output for [`CLOSURE_METHOD_KEYS`].
const CLOSURE_METHOD_KEYS_PHP: &str = r#"[4]
{"4":"v"}
{"4":"v"}
{"9":"x"}
"#;

/// A trait body is checked once per using class, so its literal's key slot is recorded per
/// class body: `int` for an `int $id` and `mixed` for a `string $id`, in the method and in a
/// closure inside it. One span-wide record joined both to `mixed` while each visit's
/// `array_keys()` kept `int`, and the int-keyed class read pointers.
#[test]
fn test_trait_literal_keys_follow_each_using_class() {
    let out = compile_and_run(TRAIT_LITERAL_KEYS);
    assert_eq!(out, TRAIT_LITERAL_KEYS_PHP);
}

/// The per-class trait literals release cleanly under heap debug.
#[test]
fn test_trait_literal_keys_follow_each_using_class_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(TRAIT_LITERAL_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, TRAIT_LITERAL_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// One trait used by an `int`-id class and a `string`-id class.
const TRAIT_LITERAL_KEYS: &str = r#"<?php
trait T {
    public function keys() { return array_keys([$this->id => 1, 7 => 2]); }
    public function first() { $a = [$this->id => 1]; foreach ($a as $k => $_) { return $k; } }
    public function viaClosure() { $f = fn() => [$this->id => "c", 9 => "d"]; return array_keys($f()); }
}
class A { use T; public int $id = 5; }
class B { use T; public string $id = "bee"; }
var_dump((new A())->keys(), (new B())->keys());
var_dump((new A())->first(), (new B())->first());
var_dump((new A())->viaClosure(), (new B())->viaClosure());
"#;

/// PHP 8.5 output for [`TRAIT_LITERAL_KEYS`].
const TRAIT_LITERAL_KEYS_PHP: &str = r#"array(2) {
  [0]=>
  int(5)
  [1]=>
  int(7)
}
array(2) {
  [0]=>
  string(3) "bee"
  [1]=>
  int(7)
}
int(5)
string(3) "bee"
array(2) {
  [0]=>
  int(5)
  [1]=>
  int(9)
}
array(2) {
  [0]=>
  string(3) "bee"
  [1]=>
  int(9)
}
"#;

/// A local bound into an array by reference (`[&$j]`) can be retyped through that alias, so it
/// is not a trusted int key: the write `$arr[0] = "elem"` makes the key the string `"elem"`.
#[test]
fn test_assoc_literal_reference_bound_keys_follow_alias_writes() {
    let out = compile_and_run(REFERENCE_BOUND_KEYS);
    assert_eq!(out, REFERENCE_BOUND_KEYS_PHP);
}

/// The reference-bound key literals release cleanly under heap debug.
#[test]
fn test_assoc_literal_reference_bound_keys_follow_alias_writes_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(REFERENCE_BOUND_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, REFERENCE_BOUND_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Literals keyed by locals that a by-reference array element rewrites.
const REFERENCE_BOUND_KEYS: &str = r#"<?php
$j = 1;
$arr = [&$j];
$arr[0] = "elem";
echo json_encode(array_keys([$j => 1])), "\n";
function viaArray() { $n = 1; $box = [&$n]; $box[0] = "ref"; return array_keys([$n => 1]); }
echo json_encode(viaArray()), "\n";
function plain() { $n = 4; return array_keys([$n => 1, $n + 1 => 2]); }
echo json_encode(plain()), "\n";
"#;

/// PHP 8.5 output for [`REFERENCE_BOUND_KEYS`].
const REFERENCE_BOUND_KEYS_PHP: &str = r#"["elem"]
["ref"]
[4,5]
"#;

/// Constant keys in property defaults keep an `int` key type: a global constant and
/// `PHP_INT_SIZE` are known integers, so `array_walk()` and `array_reverse($t, true)`
/// keep working on the copied hash (they do not support `mixed`-keyed hashes yet).
#[test]
fn test_assoc_literal_constant_keys_in_property_defaults_stay_int() {
    let out = compile_and_run(PROPERTY_DEFAULT_CONSTANT_KEYS);
    assert_eq!(out, PROPERTY_DEFAULT_CONSTANT_KEYS_PHP);
}

/// The constant-keyed property-default literals release cleanly under heap debug.
#[test]
fn test_assoc_literal_constant_keys_in_property_defaults_stay_int_under_heap_debug() {
    let out = compile_and_run_with_heap_debug(PROPERTY_DEFAULT_CONSTANT_KEYS);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, PROPERTY_DEFAULT_CONSTANT_KEYS_PHP);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Property defaults keyed by an integer global constant and by `PHP_INT_SIZE`.
const PROPERTY_DEFAULT_CONSTANT_KEYS: &str = r#"<?php
const K = 5;
class Q {
  public static $s = [K => 'a', 7 => 'b'];
  public $t = [PHP_INT_SIZE => 'x', 1 => 'y'];
}
$s = Q::$s;
array_walk($s, function ($v, $k) { echo "$k=$v\n"; });
$t = (new Q)->t;
var_dump(array_reverse($t, true));
"#;

/// PHP 8.5 output for [`PROPERTY_DEFAULT_CONSTANT_KEYS`].
const PROPERTY_DEFAULT_CONSTANT_KEYS_PHP: &str = r#"5=a
7=b
array(2) {
  [1]=>
  string(1) "y"
  [8]=>
  string(1) "x"
}
"#;
