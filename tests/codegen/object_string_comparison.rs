//! Purpose:
//! End-to-end tests for PHP comparisons between an object and a string: `__toString()` converts
//! a convertible object, and any other object ranks above the string.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP interpreter for the same program.
//! - Right-hand strings depend on `$argc`, so no comparison is folded at compile time.

use crate::support::*;

/// Shared class declarations: a convertible object, a plain object and a backed enum.
const CLASSES: &str = r##"<?php
class N { public $v; function __construct($v = "abc") { $this->v = $v; } function __toString(): string { return $this->v; } }
class P { public $x = 1; }
enum Suit: string { case H = "abc"; }
function m($x): mixed { return $x; }
$o = new N; $s = $argc > 0 ? "abc" : "x"; $p = new P;
function show(...$values) { foreach ($values as $v) { echo is_bool($v) ? ($v ? "t" : "f") : (is_int($v) ? (string) $v : "'" . $v . "'"), " "; } }
"##;

/// Compiles the shared declarations followed by `body` and returns the program's stdout.
fn run(body: &str) -> String {
    compile_and_run(&format!("{CLASSES}{body}"))
}

/// Verifies the reported program: both operand orders and `!=` compare the converted string.
#[test]
fn test_object_string_loose_equality_converts_the_object() {
    let out = run(
        r##"show($o == $s, $s == $o, $o == "abd", $o != $s, $o <> "abd", $o === $s);"##,
    );
    assert_eq!(out, "t t f f t f ");
}

/// Verifies `<=>` and every relational operator against a string, in both operand orders.
#[test]
fn test_object_string_ordering_converts_the_object() {
    let out = run(
        r##"show($o <=> $s, $s <=> $o, $o <=> "abd", "abd" <=> $o, $o < "abd", $o > "abb", "abd" > $o, "abb" >= $o, $o <= $s, $s >= $o);"##,
    );
    assert_eq!(out, "0 0 -1 1 t t t f t t ");
}

/// Verifies an object without `__toString()`, and an enum case, never equals a string and
/// ranks above it on either side.
#[test]
fn test_object_string_object_without_to_string_ranks_above_string() {
    let out = run(
        r##"show($p == $s, $s == $p, $p != $s, $p <=> $s, $s <=> $p, $p < $s, $p > $s, $p <= $s, $p >= $s, $s < $p, $s > $p, Suit::H == $s, $s == Suit::H);"##,
    );
    assert_eq!(out, "f f t 1 -1 f t f t t f f f ");
}

/// Verifies the converted text follows PHP's smart string comparison, and that empty text works.
#[test]
fn test_object_string_numeric_strings_compare_as_numbers() {
    let out = run(
        r##"$n = new N("10"); $e = new N("");
show($n == "1e1", "10.0" == $n, $n < "9", $n <=> "9", "9" < $n, $n == "10 ", $n == "10x", $e == "", "" == $e, $e == "0", $e < "a");"##,
    );
    assert_eq!(out, "t t f 1 t t f t t f t ");
}

/// Verifies `mixed` operands on either or both sides dispatch on their runtime types.
#[test]
fn test_object_string_boxed_operands_convert() {
    let out = run(
        r##"$mo = m($o); $ms = m($s); $mp = m($p);
show($mo == $ms, $ms == $mo, $mo != $ms, $mo <=> $ms, $mo < m("abd"), m("abb") < $mo, $o == $ms, $mo == $s, $o < $ms, $ms <=> $o, $o >= $ms, $mp == $ms, $mp < $ms, $ms > $mp);"##,
    );
    assert_eq!(out, "t t f 0 t t t t f 0 t f f f ");
}

/// Verifies the recursive array walk converts an element beside a string element.
#[test]
fn test_object_string_nested_array_elements_convert() {
    let out = run(
        r##"$a = [new N, 1]; $b = [$s, 1];
show($a == $b, $b == $a, $a != $b, ["k" => $o] == ["k" => $s], [[$o]] == [["abd"]]);"##,
    );
    assert_eq!(out, "t t f t f ");
}

/// Verifies `switch` converts an object subject and an object label, and skips plain objects.
#[test]
fn test_object_string_switch_converts_subject_and_labels() {
    let out = run(
        r##"switch ($o) { case "zzz": echo "z "; break; case $s: echo "match "; break; default: echo "def "; }
switch ($s) { case new N("q"): echo "q "; break; case $o: echo "label "; break; default: echo "def "; }
switch (m($o)) { case "abc": echo "literal "; break; default: echo "def "; }
switch ($p) { case "abc": echo "bad "; break; default: echo "def "; }
echo match (true) { $o == $s => "m", default => "d" };"##,
    );
    assert_eq!(out, "match label literal def m");
}

/// Verifies loose `in_array()`/`array_search()` convert and strict searches never do.
#[test]
fn test_object_string_array_searches_convert_only_when_loose() {
    let out = run(
        r##"show(in_array("abc", [new N("x"), new N]), in_array($s, [$o], true), in_array($o, ["x", "abc"]), in_array($o, ["x"]), in_array($p, ["abc"]));
show(array_search("abc", [new N("x"), new N]), array_search($o, ["a" => "x", "b" => "abc"]), array_search($s, [$o], true), array_search($o, ["x"]));
$strict = $argc > 5; show(in_array($s, [1, $o], $strict), in_array($s, [1, $o], !$strict));"##,
    );
    assert_eq!(out, "t f t f f 1 'b' f f t f ");
}

/// Verifies `min()`/`max()` order an object by its text and return the original operand.
#[test]
fn test_object_string_min_max_convert() {
    let out = run(
        r##"show((string) max(m($o), m("abd")), (string) max(m($o), m("abb")), (string) min(m("abd"), m($o)), get_debug_type(max(m($o), "abb")));"##,
    );
    assert_eq!(out, "'abd' 'abc' 'abc' 'N' ");
}

/// Verifies inherited `__toString()` and `Stringable`/union static types reach the conversion.
#[test]
fn test_object_string_inherited_and_interface_typed_objects_convert() {
    let out = run(
        r##"class M extends N {}
function viaInterface(Stringable $x, string $t): bool { return $x == $t; }
function viaUnion(N|string $x, string $t): int { return $x <=> $t; }
function viaNullable(?N $x, string $t): bool { return $x == $t; }
show(new M == $s, viaInterface(new M, $s), viaUnion(new M, "abd"), viaUnion("abe", "abd"), viaNullable(new M, $s), viaNullable(null, $s), viaNullable(null, ""));"##,
    );
    assert_eq!(out, "t t -1 1 t f t ");
}

/// Verifies a throwing `__toString()` is catchable from every comparison surface and that the
/// converted object is still destroyed exactly once.
#[test]
fn test_object_string_throwing_conversion_is_catchable() {
    let out = compile_and_run(
        r##"<?php
class T { function __toString(): string { throw new Exception("boom"); } function __destruct() { echo "~"; } }
function m($x): mixed { return $x; }
$s = $argc > 0 ? str_repeat("ab", 2) : "x";
function run(string $name, callable $f) { try { $r = $f(); echo $name, " none\n"; } catch (Exception $e) { echo $name, " ", $e->getMessage(), "\n"; } }
run("eq", fn() => new T == $s . "1");
run("eq2", fn() => $s . "1" == new T);
run("ne", fn() => new T != $s);
run("lt", fn() => (new T) < $s . "x");
run("gt", fn() => $s . "x" > new T);
run("ss", fn() => (new T) <=> $s . "x");
run("mm", fn() => m(new T) < m($s . "x"));
run("ms", fn() => m(new T) < $s . "x");
run("arr", fn() => [1, new T] == [1, $s . "x"]);
run("in", fn() => in_array($s . "x", [new T]));
run("in2", fn() => in_array(new T, ["a" . $s]));
run("as", fn() => array_search($s . "x", ["k" => new T]));
run("max", fn() => max(m(new T), $s . "x"));
run("min", fn() => min($s . "x", m(new T), $s));
run("sw", function () use ($s) { switch (new T) { case $s . "x": return 1; } return 2; });
try { new T == $s; } catch (Exception $e) { echo "stmt ", $e->getMessage(), "\n"; }
try { $x = (new T) < $s; echo "no\n"; } catch (Exception $e) { echo "stmt ", $e->getMessage(), "\n"; }
try { array_search($s, [new T]); echo "no\n"; } catch (Exception $e) { echo "stmt ", $e->getMessage(), "\n"; }"##,
    );
    assert_eq!(
        out,
        r##"~eq boom
~eq2 boom
~ne boom
~lt boom
~gt boom
~ss boom
~mm boom
~ms boom
~arr boom
~in boom
~in2 boom
~as boom
~max boom
~min boom
~sw boom
~stmt boom
~stmt boom
~stmt boom
"##
    );
}

/// Verifies constant propagation forgets a program global that a conversion rewrites, when the
/// global's name is a folded `$GLOBALS` key or the writer is declared after the reads.
#[test]
fn test_object_string_conversion_rewrites_a_propagated_global() {
    let prelude = r#"class W { function __toString(): string { bump(); return "w"; } } $w = new W; "#;
    let writers = [
        r#" function bump() { global $flag; $flag = "new"; }"#,
        r#" function bump() { $n = "fl" . "ag"; $GLOBALS[$n] = "new"; }"#,
    ];
    let body = r#"
$flag = "old"; $r = $w < "x"; echo $flag, "|";
$flag = "old"; $r = $w == "x"; echo $flag, "|";
$flag = "old"; $r = [$w] == ["x"]; echo $flag, "|";
$flag = "old"; $s = "a" . $w; echo $flag, "|";
$flag = "old"; if ($w == "w") { echo $flag, "|"; }
$flag = "old"; if ($argc > 5) { echo 1; } elseif ($w == "x") { echo 2; } else { echo $flag, "|"; }
$flag = "old"; switch ($w) { case "a": echo 1; break; case "b": echo 2; break; default: echo $flag, "|"; } echo $flag, "|";
$flag = "old"; for ($i = 0; $i < 2; $i++) { echo $flag, "|"; $r = $w == "x"; } echo $flag;
"#;
    for writer in writers {
        let out = compile_and_run(&format!("<?php {prelude}{body}{writer}"));
        assert_eq!(out, "new|new|new|new|new|new|new|new|old|new|new", "writer: {writer}");
    }
}

/// Verifies dead-code elimination does not reuse a branch fact about a program global after a
/// conversion inside that branch rewrites it, at the top level and in a function.
#[test]
fn test_object_string_conversion_ends_a_guard_on_a_global() {
    let out = compile_and_run(
        r#"<?php
class W { function __toString(): string { bump(); return "w"; } }
function guarded($w) {
    global $flag;
    if ($flag === "old") { $r = $w == "x"; if ($flag === "old") { echo "stale|"; } else { echo $flag, "|"; } }
}
$w = new W;
$flag = $argc > 0 ? "old" : "other"; $n = $argc;
if ($flag === "old") { $r = $w < "x"; if ($flag === "old") { echo "stale|"; } else { echo $flag, "|"; } }
$flag = $argc > 0 ? "old" : "other";
if ($flag === "old") {
    switch ($w) {
        case "a": echo 1; break;
        case "b": echo 2; break;
        default: if ($flag === "old") { echo "stale|"; } else { echo $flag, "|"; }
    }
    if ($flag === "old") { echo "stale|"; } else { echo $flag, "|"; }
}
$n = $argc;
if ($n > 0) { $r = $w == "w"; if ($n > 0) { echo "stale|"; } else { echo $n, "|"; } }
$flag = "old"; guarded($w);
function bump() { global $flag, $n; $flag = "new"; $n = -5; }"#,
    );
    assert_eq!(out, "new|new|new|-5|new|");
}
