//! Purpose:
//! Verifies that taking a reference to a local that no executed path assigned creates it as null.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Each fixture runs both the path that skips the assignment and the path that takes it.
//! - Statements after a branch can be copied into its arms, so one name is referenced from an arm
//!   that assigned it and from an arm that did not. Both must agree on the shared cell's layout.
//! - Every run also asserts a clean heap-debug leak summary.

use crate::support::*;

/// Argument vector that makes `$argc > 5` true.
const TAKEN: &[&str] = &["a", "b", "c", "d", "e", "f"];

/// Compiles `source` once and checks stdout and the leak summary with the top-level branch skipped,
/// then taken.
fn assert_clean_runs(source: &str, skipped: &str, taken: &str) {
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&[], TAKEN]);
    for (output, expected) in outputs.iter().zip([skipped, taken]) {
        assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
        assert_eq!(output.stdout, expected, "{}", output.stderr);
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    }
}

/// A top-level reference to a local only a skipped branch assigned creates it as null, for every
/// payload kind, and both names keep sharing later writes.
#[test]
fn test_top_level_reference_creates_a_skipped_local_as_null() {
    let source = r#"<?php
class Payload { public int $id = 7; }
if ($argc > 5) { $int = 1; }
$intRef = &$int;
var_dump($int, $intRef);
$intRef = 2;
var_dump($int);
$int = 3;
var_dump($intRef);
if ($argc > 5) { $string = "taken" . $argc; }
$stringRef = &$string;
var_dump($string);
$stringRef = "alias" . $argc;
var_dump($string);
if ($argc > 5) { $array = [1, $argc]; }
$arrayRef = &$array;
var_dump($array);
$arrayRef[] = 9;
var_dump(count($array));
if ($argc > 5) { $float = 1.5; $bool = true; $object = new Payload; }
$floatRef = &$float;
$boolRef = &$bool;
$objectRef = &$object;
var_dump($float, $bool, $object === null);
$objectRef = new Payload;
var_dump($object->id);
"#;
    assert_clean_runs(
        source,
        concat!(
            "NULL\n",
            "NULL\n",
            "int(2)\n",
            "int(3)\n",
            "NULL\n",
            "string(6) \"alias1\"\n",
            "NULL\n",
            "int(1)\n",
            "NULL\n",
            "NULL\n",
            "bool(true)\n",
            "int(7)\n",
        ),
        concat!(
            "int(1)\n",
            "int(1)\n",
            "int(2)\n",
            "int(3)\n",
            "string(6) \"taken7\"\n",
            "string(6) \"alias7\"\n",
            "array(2) {\n",
            "  [0]=>\n",
            "  int(1)\n",
            "  [1]=>\n",
            "  int(7)\n",
            "}\n",
            "int(3)\n",
            "float(1.5)\n",
            "bool(true)\n",
            "bool(false)\n",
            "int(7)\n",
        ),
    );
}

/// The same shapes inside a function, where the statements after the branch are copied into its
/// arms, keep the taken value and create null on the skipped path.
#[test]
fn test_function_reference_creates_a_skipped_local_as_null() {
    let source = r#"<?php
function show($v) { echo $v === null ? "null" : (is_array($v) ? "[" . implode(",", $v) . "]" : $v), " "; }
function ints(int $n): void {
    if ($n > 5) { $x = 1; }
    $r = &$x;
    show($x); $r = 2; show($x); $x = 3; show($r);
}
function strings(int $n): void {
    if ($n > 5) { $x = "taken" . $n; }
    $r = &$x;
    show($x); $r .= "+alias"; show($x); $x = "local" . $n; show($r);
}
function arrays(int $n): void {
    if ($n > 5) { $x = [1, $n]; }
    $r = &$x;
    show($x); $r[] = 4; show($x); $x[] = 5; show($r);
}
function returned(int $n) {
    if ($n > 5) { $x = "kept" . $n; }
    $r = &$x;
    return $r;
}
foreach ([1, 9, 1] as $n) { ints($n); strings($n); arrays($n); show(returned($n)); echo "\n"; }
"#;
    let expected = concat!(
        "null 2 3 null +alias local1 null [4] [4,5] null \n",
        "1 2 3 taken9 taken9+alias local9 [1,9] [1,9,4] [1,9,4,5] kept9 \n",
        "null 2 3 null +alias local1 null [4] [4,5] null \n",
    );
    assert_clean_runs(source, expected, expected);
}

/// Every construct that can skip an assignment, not only `if`, leaves the reference a null to
/// create: `elseif`, `switch`, `while`, `try`, `&&`, a ternary, `match`, and no assignment at all.
#[test]
fn test_reference_after_other_branch_forms_creates_null() {
    let source = r#"<?php
function show($v) { echo $v === null ? "null" : (is_array($v) ? "[" . implode(",", $v) . "]" : $v), " "; }
function chain(int $n): void {
    if ($n > 5) { $x = 1; } elseif ($n > 2) { $x = 2; }
    $r = &$x; show($x); $r = 8; show($x);
}
function switched(int $n): void {
    switch ($n) { case 3: $x = "three" . $n; break; case 9: $x = "nine" . $n; break; }
    $r = &$x; show($x); $r = "s" . $n; show($x);
}
function looped(int $n): void {
    while ($n > 5) { $x = [$n]; $n--; }
    $r = &$x; show($x); $r = [0]; show($x);
}
function caught(int $n): void {
    try { if ($n < 5) { throw new Exception("skip"); } $x = "body" . $n; } catch (Exception $e) { echo "caught "; }
    $r = &$x; show($x); $r = "s" . $n; show($x);
}
function shortCircuit(int $n): void {
    $n > 5 && $x = 6;
    $r = &$x; show($x); $r = 7; show($x);
}
function ternary(int $n): void {
    $n > 5 ? $x = "t" . $n : 0;
    $r = &$x; show($x); $r = "s" . $n; show($x);
}
function matched(int $n): void {
    $z = match (true) { $n > 5 => $x = 4, default => 0 };
    $r = &$x; show($x); $r = $z; show($x);
}
function never(): void { $r = &$x; show($x); $r = "s"; show($x); }
foreach ([1, 3, 9] as $n) {
    chain($n); switched($n); looped($n); caught($n); shortCircuit($n); ternary($n); matched($n); never();
    echo "\n";
}
"#;
    let expected = concat!(
        "null 8 null s1 null [0] caught null s1 null 7 null s1 null 0 null s \n",
        "2 8 three3 s3 null [0] caught null s3 null 7 null s3 null 0 null s \n",
        "1 8 nine9 s9 [6] [0] body9 s9 6 7 t9 s9 4 4 null s \n",
    );
    assert_clean_runs(source, expected, expected);
}

/// A loop body that takes the reference again must not turn the value an earlier iteration left
/// back into null.
#[test]
fn test_reference_inside_a_loop_keeps_earlier_iterations() {
    let source = r#"<?php
function show($v) { echo $v === null ? "null" : (is_array($v) ? "[" . implode(",", $v) . "]" : $v), " "; }
function assignedLate(int $n): void {
    for ($i = 0; $i < 4; $i++) {
        if ($i === $n) { $x = "at" . $i; }
        $r = &$x;
        show($x);
    }
}
function accumulated(int $n): void {
    for ($i = 0; $i < 3; $i++) {
        if ($n > 5 && $i === 0) { $x = [$n]; }
        $r = &$x;
        $r[] = $i;
        show($x);
    }
}
foreach ([1, 9] as $n) { assignedLate($n); accumulated($n); echo "\n"; }
"#;
    let expected = concat!(
        "null at1 at1 at1 [0] [0,1] [0,1,2] \n",
        "null null null null [9,0] [9,0,1] [9,0,1,2] \n",
    );
    assert_clean_runs(source, expected, expected);
}

/// By-reference captures create the missing local, whether the closure only reads it or writes
/// it, and keep sharing the variable after the capture.
#[test]
fn test_by_reference_captures_create_skipped_locals_as_null() {
    let source = r#"<?php
function show($v) { echo $v === null ? "null" : (is_array($v) ? "[" . implode(",", $v) . "]" : $v), " "; }
function reads(int $n): void {
    if ($n > 5) { $i = 1; $s = "taken" . $n; $a = [$n]; }
    $f = function () use (&$i, &$s, &$a) { show($i); show($s); show($a); };
    $f(); show($i); show($s); show($a);
    $i = 2; $s = "later" . $n; $a = [3, $n];
    $f();
}
function writes(int $n): void {
    if ($n > 5) { $i = 1; $s = "taken" . $n; $a = [$n]; }
    $f = function () use (&$i, &$s, &$a, $n) { show($i); show($s); show($a); $i = 5; $s = "inner" . $n; $a[] = 6; };
    $f(); show($i); show($s); show($a);
}
foreach ([1, 9, 1] as $n) { reads($n); writes($n); echo "\n"; }
if ($argc > 5) { $top = "taken" . $argc; }
$g = function () use (&$top) { show($top); $top = "inner"; };
$g(); show($top); $top = "outer"; $g();
"#;
    assert_clean_runs(
        source,
        concat!(
            "null null null null null null 2 later1 [3,1] null null null 5 inner1 [6] \n",
            "1 taken9 [9] 1 taken9 [9] 2 later9 [3,9] 1 taken9 [9] 5 inner9 [9,6] \n",
            "null null null null null null 2 later1 [3,1] null null null 5 inner1 [6] \n",
            "null inner outer ",
        ),
        concat!(
            "null null null null null null 2 later1 [3,1] null null null 5 inner1 [6] \n",
            "1 taken9 [9] 1 taken9 [9] 2 later9 [3,9] 1 taken9 [9] 5 inner9 [9,6] \n",
            "null null null null null null 2 later1 [3,1] null null null 5 inner1 [6] \n",
            "taken7 inner outer ",
        ),
    );
}

/// By-reference arguments create the missing local as null and pass the taken branch's value
/// through untouched, for functions, methods, constructors, closures and `mixed` parameters.
#[test]
fn test_by_reference_arguments_create_skipped_locals_as_null() {
    let source = r#"<?php
function show($v) { echo $v === null ? "null" : (is_array($v) ? "[" . implode(",", $v) . "]" : $v), " "; }
function put(&$p, $value): void { show($p); $p = $value; }
function append(mixed &$p): void { show($p); $p[] = 2; }
class Sink {
    public function __construct(&$p) { show($p); $p = "built"; }
    public function put(&$p): void { show($p); $p = [7]; }
    public static function stat(&$p): void { show($p); $p = 8; }
}
function run(int $n): void {
    if ($n > 5) { $i = 1; $s = "taken" . $n; $a = [$n]; $b = "b" . $n; $c = [$n, $n]; $d = 4; $e = "e" . $n; }
    put($i, 10); show($i);
    put($s, "written" . $n); show($s);
    append($a); show($a);
    new Sink($b); show($b);
    (new Sink($i))->put($c); show($c);
    Sink::stat($d); show($d);
    $f = function (&$p) { show($p); $p = "closure"; };
    $f($e); show($e);
}
foreach ([1, 9, 1] as $n) { run($n); echo "\n"; }
if ($argc > 5) { $top = "taken" . $argc; }
put($top, [1, 2]); show($top);
"#;
    assert_clean_runs(
        source,
        concat!(
            "null 10 null written1 null [2] null built 10 null [7] null 8 null closure \n",
            "1 10 taken9 written9 [9] [9,2] b9 built 10 [9,9] [7] 4 8 e9 closure \n",
            "null 10 null written1 null [2] null built 10 null [7] null 8 null closure \n",
            "null [1,2] ",
        ),
        concat!(
            "null 10 null written1 null [2] null built 10 null [7] null 8 null closure \n",
            "1 10 taken9 written9 [9] [9,2] b9 built 10 [9,9] [7] 4 8 e9 closure \n",
            "null 10 null written1 null [2] null built 10 null [7] null 8 null closure \n",
            "taken7 [1,2] ",
        ),
    );
}

/// References stored in arrays and properties create the missing local through the same boxed
/// cell, and writes on either side stay visible on the other.
#[test]
fn test_reference_elements_and_properties_create_skipped_locals_as_null() {
    let source = r#"<?php
function show($v) { echo $v === null ? "null" : (is_array($v) ? "[" . implode(",", $v) . "]" : $v), " "; }
class Holder { public $any; public ?string $text = "initial"; public static $shared; }
function run(int $n): void {
    if ($n > 5) { $a = 1; $b = "b" . $n; $c = [$n]; $d = "d" . $n; $e = "e" . $n; $f = [$n]; $g = "g" . $n; }
    $list = [&$a, 2]; show($a); $list[0] = 3; show($a);
    $map = ["k" => &$b]; show($b); $b = "new" . $n; show($map["k"]);
    $set = []; $set[0] = &$c; show($c); $set[0] = "set" . $n; show($c);
    $holder = new Holder;
    $holder->any = &$d; show($d); $holder->any = [4]; show($d);
    $holder->text = &$e; show($e); $holder->text = "text" . $n; show($e);
    Holder::$shared = &$f; show($f); Holder::$shared = 5; show($f);
    call_user_func_array(function (&$p) { show($p); $p = "called"; }, [&$g]); show($g);
}
foreach ([1, 9] as $n) { run($n); echo "\n"; }
Holder::$shared = null;
"#;
    let expected = concat!(
        "null 3 null new1 null set1 null [4] null text1 null 5 null called \n",
        "1 3 b9 new9 [9] set9 d9 [4] e9 text9 [9] 5 g9 called \n",
    );
    assert_clean_runs(source, expected, expected);
}
