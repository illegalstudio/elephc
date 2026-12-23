//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of types, named arguments variadics, including named arguments unknown variadic named args keep string keys, named arguments variadic mixes positional and named extra args, and named arguments variadic after long spread keeps tail and named args.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies user-defined variadic functions accept unknown named args as string-keyed variadic entries;
/// `show(head: 1, extra: 2)` outputs "extra=2;" with "extra" as the string key in `...$rest`.
#[test]
fn test_named_arguments_unknown_variadic_named_args_keep_string_keys() {
    let out = compile_and_run(
        r#"<?php
function show($head, ...$rest) {
    foreach ($rest as $key => $value) {
        echo $key . "=" . $value . ";";
    }
}
show(head: 1, extra: 2);
"#,
    );
    assert_eq!(out, "extra=2;");
}

/// Verifies user-defined variadic functions mix positional and named extra args;
/// `show(1, 2, extra: 3)` outputs "0=2;extra=3;" (positional in `$rest` with numeric keys, named with string key).
#[test]
fn test_named_arguments_variadic_mixes_positional_and_named_extra_args() {
    let out = compile_and_run(
        r#"<?php
function show($head, ...$rest) {
    foreach ($rest as $key => $value) {
        echo $key . "=" . $value . ";";
    }
}
show(1, 2, extra: 3);
"#,
    );
    assert_eq!(out, "0=2;extra=3;");
}

/// Verifies a spread longer than the required params followed by named args fills the variadic tail correctly;
/// `show(...[1, 2, 3], extra: 4)` outputs "head=1;0=2;1=3;extra=4;".
#[test]
fn test_named_arguments_variadic_after_long_spread_keeps_tail_and_named_args() {
    let out = compile_and_run(
        r#"<?php
function show($head, ...$rest) {
    echo "head=" . $head . ";";
    foreach ($rest as $key => $value) {
        echo $key . "=" . $value . ";";
    }
}
show(...[1, 2, 3], extra: 4);
"#,
    );
    assert_eq!(out, "head=1;0=2;1=3;extra=4;");
}

/// Verifies a spread that exactly fills the variadic head followed by named args works correctly;
/// `show(...[1], extra: 4)` outputs "head=1;extra=4;".
#[test]
fn test_named_arguments_variadic_after_exact_spread_keeps_named_arg() {
    let out = compile_and_run(
        r#"<?php
function show($head, ...$rest) {
    echo "head=" . $head . ";";
    foreach ($rest as $key => $value) {
        echo $key . "=" . $value . ";";
    }
}
show(...[1], extra: 4);
"#,
    );
    assert_eq!(out, "head=1;extra=4;");
}

/// Verifies static assoc spread supplying named args before a positional spread that fills variadic tail;
/// `sum_variadic(...["head" => 10], ...[20, 30])` outputs "60".
#[test]
fn test_static_assoc_spread_named_then_positional_spread_variadic_tail() {
    let out = compile_and_run(
        r#"<?php
function stamp_triplet($a, $b, $c = 30) {
    echo $a;
    echo ",";
    echo $b;
    echo ",";
    echo $c;
    echo "\n";
}

function sum_variadic($head, ...$rest) {
    $total = $head;
    foreach ($rest as $v) {
        $total += $v;
    }
    echo $total;
    echo "\n";
}

stamp_triplet(...["b" => 2, "a" => 1], c: 3);
sum_variadic(...["head" => 10], ...[20, 30]);
"#,
    );
    assert_eq!(out, "1,2,3\n60\n");
}

/// Verifies multiple positional spreads continue into the variadic tail and fill it;
/// `f(...[10], ...[7, 30])` outputs "10:7:[30]" (a=10, b=7 from second spread, rest=[30]).
#[test]
fn test_multiple_positional_spreads_continue_into_variadic_tail() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b = 20, ...$rest) {
    echo $a . ":" . $b . ":" . json_encode($rest);
}
f(...[10], ...[7, 30]);
"#,
    );
    assert_eq!(out, "10:7:[30]");
}

/// Verifies an assoc spread after a positional spread keeps extra string-keyed entries in the variadic;
/// `f(...[10], ...["b" => 7, "x" => 30])` outputs "10:7:{\"x\":30}".
#[test]
fn test_assoc_spread_extra_after_positional_spread_keeps_variadic_key() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b = 20, ...$rest) {
    echo $a . ":" . $b . ":" . json_encode($rest);
}
f(...[10], ...["b" => 7, "x" => 30]);
"#,
    );
    assert_eq!(out, "10:7:{\"x\":30}");
}

/// Verifies multiple assoc spread extras after a positional spread are all kept in the variadic tail;
/// `f(...[10], ...["b" => 7, "x" => 30, "y" => 40])` outputs "10:7:{\"x\":30,\"y\":40}".
#[test]
fn test_assoc_spread_extras_after_positional_spread_keep_variadic_keys() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b = 20, ...$rest) {
    echo $a . ":" . $b . ":" . json_encode($rest);
}
f(...[10], ...["b" => 7, "x" => 30, "y" => 40]);
"#,
    );
    assert_eq!(out, "10:7:{\"x\":30,\"y\":40}");
}

/// Regression for #2447: a variadic that collects an extra named argument is still an array, so
/// `is_array()`, `count()`, string-key reads and array builtins accept it like PHP does.
#[test]
fn test_named_extra_collected_by_variadic_is_an_array() {
    let out = compile_and_run(
        r#"<?php
function h(string $s, ...$rest) {
    var_dump(is_array($rest), count($rest));
    echo $s, ":", $rest["extra"] ?? "-", ":", implode(",", array_keys($rest)), "\n";
}
h(s: "a", extra: "x");
h("b", extra: 1);
h("c", 2, extra: 3);
h("d", 4, 5);
function t(string $s, int ...$rest) { echo $s, count($rest), json_encode($rest), "\n"; }
t("e", extra: 6);
class C { public function m($a, ...$rest) { echo $a, count($rest), json_encode($rest), "\n"; } }
(new C)->m("f", extra: 7);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nint(1)\na:x:extra\nbool(true)\nint(1)\nb:1:extra\nbool(true)\nint(2)\nc:3:0,extra\nbool(true)\nint(2)\nd:-:0,1\ne1{\"extra\":6}\nf1{\"extra\":7}\n"
    );
}

/// Regression for #2386: a spread plus a named argument fills the variadic with both entries,
/// and the collector stays countable.
#[test]
fn test_spread_plus_named_arg_fills_variadic_rest_array() {
    let out = compile_and_run(
        r#"<?php
function f($a, ...$rest) { var_dump($rest); echo count($rest), "\n"; print_r($rest); }
f(...[1, 2], x: 3);
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  int(2)\n  [\"x\"]=>\n  int(3)\n}\n2\nArray\n(\n    [0] => 2\n    [x] => 3\n)\n"
    );
}

/// A function filled both by a direct named call and by `call_user_func_array()` with string
/// keys reads one collector layout from every caller.
#[test]
fn test_named_variadic_tail_shared_with_call_user_func_array() {
    let out = compile_and_run(
        r#"<?php
function h($a, ...$rest) { echo is_array($rest) ? "A" : "N", count($rest), json_encode($rest), "\n"; }
h(1, extra: 5);
$args = ["a" => 1, "x" => 2];
call_user_func_array('h', $args);
call_user_func_array('h', [1, 2, 3]);
$g = h(...);
$g(1, y: 7);
"#,
    );
    assert_eq!(out, "A1{\"extra\":5}\nA1{\"x\":2}\nA2[2,3]\nA1{\"y\":7}\n");
}

/// Forwarding a collector that holds named extras keeps their keys, for functions and methods,
/// after positional extras, through an alias and behind an explicit prefix argument.
#[test]
fn test_forwarded_variadic_keeps_named_extras() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function sink(...$args) { echo count($args), json_encode($args), "\n"; }
function relay(...$rest) { sink(...$rest); }
relay(x: 1);
relay(1, "b", x: "c");
relay(1, "b");
relay();
function alias(...$rest) { $copy = $rest; sink(...$copy); }
alias(y: 2);
function tail(string $s, ...$rest) { echo $s, json_encode($rest), "\n"; }
function prefixed(...$rest) { tail("t", ...$rest); }
prefixed(3, z: 4);
class C {
    public function take(...$args) { echo json_encode($args), "\n"; }
    public function relay(...$rest) { $this->take(...$rest); }
}
(new C)->relay(k: "v");
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "1{\"x\":1}\n3{\"0\":1,\"1\":\"b\",\"x\":\"c\"}\n2[1,\"b\"]\n0[]\n1{\"y\":2}\nt{\"0\":3,\"z\":4}\n{\"k\":\"v\"}\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An interface call reaches a by-reference method with an extra defaulted parameter through an
/// adapter that forwards surplus arguments into the compiler's hidden collector. That collector
/// stores the argument count first and stays a packed list, unlike a source variadic.
#[test]
fn test_interface_adapter_forwards_surplus_arguments_to_hidden_collector() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
interface RefContract { public function f(int &$value): int; }
class RefValue implements RefContract {
    public function f(int &$value, int $extra = 2): int {
        $value += $extra;
        echo func_num_args(), json_encode(func_get_args()), " ";
        return $value;
    }
}
function update(RefContract $object, int &$value): int { return $object->f($value); }
function surplus(RefContract $object, int &$value): int { return $object->f($value, 5, 6); }
$n = 3;
echo update(new RefValue(), $n), ",", $n, "\n";
echo surplus(new RefValue(), $n), ",", $n, "\n";
echo count(debug_backtrace()), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1[5] 5,5\n3[10,5,6] 10,10\n0\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
