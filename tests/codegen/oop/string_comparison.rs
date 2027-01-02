//! Purpose:
//! Regression tests for comparing an object with a string.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - PHP converts the object through `__toString()`. The expected output comes from `php -n`, and
//!   every program must end with a clean heap.

use super::*;

/// The helpers every program starts with: `T` prints `!` each time it is converted.
const PRELUDE: &str = r#"<?php
class T { public $v; function __construct($v) { $this->v = $v; } function __toString(): string { echo "!"; return $this->v; } }
function b($x) { echo $x ? "T" : "F"; }
function i($x) { echo $x < 0 ? "-" : ($x > 0 ? "+" : "0"); }
function mx($x) { return $x; }
"#;

/// Runs `body` and compares its output with PHP's, requiring a clean heap.
fn assert_comparisons(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{PRELUDE}{body}"));
    assert_eq!(out.stdout, expected, "{body}\n{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{body}\n{}", out.stderr);
}

/// Verifies: `asort()` converts the objects, and a method that throws or overwrites the sorted variable leaves the heap intact.
#[test]
fn test_object_string_asort_runs_to_string() {
    assert_comparisons(
        r#"$a = ["k" => "m", "l" => new T("b"), "q" => "z"];
asort($a); echo implode(",", array_keys($a)), "|"; arsort($a); echo implode(",", array_keys($a)), "|";
class Z { function __toString(): string { throw new Exception("z"); } }
$b = ["k" => "m", "l" => "b", "q" => new Z, "r" => "a", "s" => "c"];
try { asort($b); } catch (Exception $e) { echo $e->getMessage(); } $n = 0; foreach ($b as $v) $n++; ksort($b); echo $n, implode(",", array_keys($b)), "|";
class G { function __toString(): string { global $g; $g = ["x" => "y"]; return "gg"; } }
$g = ["k" => "m", "l" => new G, "q" => "a" . $argc]; asort($g); echo "done";
"#,
        "!!l,k,q|!q,k,l|z5k,l,q,r,s|done",
    );
}

/// Verifies: `==` and `!=` convert the object on either side, each time.
#[test]
fn test_object_string_equality_runs_to_string() {
    assert_comparisons(
        r#"$t = new T("10"); b($t == "10"); b("10" == $t); b($t == "1e1"); b($t == "a"); b($t != "a"); b("10" <> $t); echo "|";
$m = mx(new T("a")); b($m == "a"); b(mx("b") == $m); b($m == mx(new T("a"))); echo "|";
class P { public ?T $p = null; } $p = new P; b($p->p == ""); b($p->p == "v"); $p->p = new T("v"); b($p->p == "v");
"#,
        "!T!T!T!F!T!F|!T!FT|TF!T",
    );
}

/// Verifies: `<`, `<=`, `>`, `>=` and `<=>` order the text of the object.
#[test]
fn test_object_string_ordering_runs_to_string() {
    assert_comparisons(
        r#"$t = new T("m"); b($t < "z"); b($t <= "m"); b($t > "a"); b($t >= "z"); b("a" < $t); b("z" <= $t); echo "|";
i($t <=> "a"); i($t <=> "m"); i("a" <=> $t); i(mx($t) <=> "z"); b(new T("10") > "9"); echo "|";
function cmp(T|string|null $a, ?string $b) { i($a <=> $b); b($a < $b); } cmp($t, "n"); cmp("a", "b"); cmp(null, "");
"#,
        "!T!T!T!F!T!F|!+!0!-!-!T|!-!T-T0F",
    );
}

/// Verifies: An object without the method ranks above every string, and an enum case is not comparable.
#[test]
fn test_object_string_objects_without_to_string() {
    assert_comparisons(
        r#"class N { public $v = 1; } enum E: string { case A = "a"; } $n = new N;
b($n == "N"); b("" == $n); b($n != "a"); i($n <=> "a"); i("a" <=> $n); b($n < "a"); b("z" < $n); echo "|";
function text($e, string $s) { b($e == $s); b($e < $s); b($e > $s); b($s < $e); i($e <=> $s); i($s <=> $e); } text($n, "a");
"#,
        "FFT+-FT|FFTT+-",
    );
}

/// Verifies: `switch`, loose `in_array()` and array comparison share the rule.
#[test]
fn test_object_string_switch_and_in_array_run_to_string() {
    assert_comparisons(
        r#"switch (new T("b")) { case "a": echo 1; break; case "b": echo 2; break; default: echo 3; } echo "|";
switch ("z") { case new T("y"): echo 5; break; case new T("z"): echo 6; } echo "|";
switch (new T("e")) { case "x": case "y": } echo "|";
b(in_array("a", [new T("b"), new T("a")])); b(in_array("a", [new T("a")], true)); b([new T("a")] == ["a"]); b(["k" => "b"] == ["k" => new T("a")]);
"#,
        "!!2|!!6|!!|!!TF!T!F",
    );
}

/// Verifies: An exception of the method reaches the catch block and leaves nothing behind.
#[test]
fn test_object_string_to_string_that_throws() {
    assert_comparisons(
        r#"class Z { function __toString(): string { throw new Exception("z"); } }
foreach (["a", "b"] as $q) {
    try { b(new Z == $q . "x"); } catch (Exception $e) { echo $e->getMessage(), 1; }
    try { b($q . "y" < new Z); } catch (Exception $e) { echo $e->getMessage(), 2; }
    try { i(mx(new Z) <=> $q . "w"); } catch (Exception $e) { echo $e->getMessage(), 3; }
    try { switch (new Z) { case "a": } } catch (Exception $e) { echo $e->getMessage(), 4; }
    try { b([$q . "u"] == [new Z]); } catch (Exception $e) { echo $e->getMessage(), 5; }
}
"#,
        "z1z2z3z4z5z1z2z3z4z5",
    );
}

/// Verifies: The method runs on every evaluation and can release the compared object.
#[test]
fn test_object_string_to_string_that_changes_state() {
    assert_comparisons(
        r#"class S { public $n = 0; function __toString(): string { return "s" . $this->n++; } }
$s = new S; if ($s == "s0") { if ($s == "s0") { echo "same"; } else { echo "changed"; } } $s < "q"; $s <=> "q"; $s == "q"; echo $s->n, "|";
class G { function __toString(): string { global $g; $g = null; return "gg"; } function __destruct() { echo "~"; } }
$g = new G; b($g == "gg"); b($g === null); $g = mx(new G); b("gg" < $g); b($g === null);
"#,
        "changed5|~TT~FT",
    );
}

/// Verifies: `eval()` code converts native and eval-declared objects, and compiled code converts
/// an object whose class `eval()` declared.
#[test]
fn test_object_string_comparison_in_eval() {
    let out = compile_and_run(&format!("{PRELUDE}{}", r##"$code = $argc > 0 ? 'class V { function __toString(): string { echo "#"; return "v"; } } $v = new V;
b($v == "v"); b("w" == $v); b($v < "w"); i("a" <=> $v); b(new T("a") == "a"); b(in_array("v", ["x", $v]));
switch (new T("s")) { case "r": echo 1; break; case "s": echo 2; }
try { b(new Z == "a"); } catch (Exception $e) { echo $e->getMessage(); }' : "";
class Z { function __toString(): string { throw new Exception("z"); } }
eval($code);
b($v == "v"); b("a" < $v);
"##));
    assert_eq!(out, "#T#F#T#-!T#T!!2z#T#T");
}
