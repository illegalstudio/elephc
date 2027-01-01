//! Purpose:
//! Regression tests for the runtime element `value_type` tag that array builtins leave in the
//! indexed-array header.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `tests/codegen/arrays/indexed.rs`.
//!
//! Key details:
//! - Every array reaches an untyped parameter, which only has the header tag to tell a float or a
//!   bool slot from an integer one. A missing tag printed the raw IEEE-754 bits as an integer.
//! - Bool sources come from `$argc` comparisons: a literal `[true, false]` widens to
//!   `array<mixed>` and would never exercise the raw bool slots.
//! - Every fixture asserts a clean heap-debug leak summary, because the callable tag also makes
//!   the deep free release each slot.

use super::*;
use crate::support::compile_and_run_with_heap_debug;

/// Asserts the fixture's stdout and that heap verification found neither leaks nor corruption.
fn assert_tagged_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Verifies a bare scalar `$replacement` keeps the receiver readable as floats, bools and ints:
/// the insert helper copies the one-element shell's tag onto the receiver.
#[test]
fn test_array_splice_scalar_replacement_keeps_the_receiver_element_tag() {
    assert_tagged_output(
        r#"<?php
function show($label, $xs) { echo $label, ":"; foreach ($xs as $x) { echo " "; var_dump($x); } }
$f = [1.5, 2.5, 3.5]; array_splice($f, 1, 1, 9.5); show("float", $f);
$b = [$argc > 0, $argc > 5]; array_splice($b, 1, 1, $argc > 0); show("bool", $b);
$i = [1, 2, 3]; array_splice($i, 1, 1, 9); show("int", $i);
$s = ["a", "b"]; array_splice($s, 1, 1, "z"); show("string", $s);
$m = [1, "a", 2.5]; array_splice($m, 1, 1, 3.5); show("mixed", $m);
$g = [1.5]; for ($n = 0; $n < 6; $n++) { array_splice($g, 1, 0, $n + 0.5); } show("grown", $g);
$c = [1.5, 2.5]; $copy = $c; array_splice($c, 0, 1, 8.5); show("split", $c); show("copy", $copy);
"#,
        r#"float: float(1.5)
 float(9.5)
 float(3.5)
bool: bool(true)
 bool(true)
int: int(1)
 int(9)
 int(3)
string: string(1) "a"
 string(1) "z"
mixed: int(1)
 float(3.5)
 float(2.5)
grown: float(1.5)
 float(5.5)
 float(4.5)
 float(3.5)
 float(2.5)
 float(1.5)
 float(0.5)
split: float(8.5)
 float(2.5)
copy: float(1.5)
 float(2.5)
"#,
    );
}

/// Verifies the removed-elements array is tagged with and without a replacement, when it is empty
/// and appended to later, and when it is boxed into another container.
#[test]
fn test_array_splice_removed_elements_carry_their_element_tag() {
    assert_tagged_output(
        r#"<?php
function show($label, $xs) { echo $label, ":"; foreach ($xs as $x) { echo " "; var_dump($x); } }
$f = [1.5, 2.5, 3.5]; $r = array_splice($f, 0, 2); show("float", $r); show("rest", $f);
$b = [$argc > 0, $argc > 5, $argc > 0]; $r = array_splice($b, 0, 2, $argc > 5); show("bool", $r); show("rest", $b);
$e = [1.5, 2.5]; $r = array_splice($e, 1, 0, 3.5); $r[] = 4.5; show("appended", $r);
$n = [1.5, 2.5]; show("null", array_splice($n, 0, 1, null));
$j = [1.5, 2.5]; echo json_encode(["k" => array_splice($j, 0, 1)]), "\n";
$s = ["a", "b"]; show("string", array_splice($s, 0, 1));
"#,
        r#"float: float(1.5)
 float(2.5)
rest: float(3.5)
bool: bool(true)
 bool(false)
rest: bool(false)
 bool(true)
appended: float(4.5)
null: float(1.5)
{"k":[1.5]}
string: string(1) "a"
"#,
    );
}

/// Verifies `array_reverse()` tags float, bool, int, string and nested results, including when
/// another builtin consumes the reversed array.
#[test]
fn test_array_reverse_result_carries_its_element_tag() {
    assert_tagged_output(
        r#"<?php
function show($label, $xs) { echo $label, ":"; foreach ($xs as $x) { echo " "; var_dump($x); } }
show("float", array_reverse([1.5, 2.5]));
show("bool", array_reverse([$argc > 0, $argc > 5]));
show("int", array_reverse([1, 2]));
show("string", array_reverse(["a", "b"]));
foreach (array_reverse([[1.5], [2.5]]) as $row) { show("row", $row); }
show("sliced", array_slice(array_reverse([1.5, 2.5, 3.5]), 0, 2));
$d = [1.5, 2.5]; show("merged", array_merge(array_reverse($d), $d));
show("spliced", array_reverse(array_splice($d, 0, 2)));
"#,
        r#"float: float(2.5)
 float(1.5)
bool: bool(false)
 bool(true)
int: int(2)
 int(1)
string: string(1) "b"
 string(1) "a"
row: float(2.5)
row: float(1.5)
sliced: float(3.5)
 float(2.5)
merged: float(2.5)
 float(1.5)
 float(1.5)
 float(2.5)
spliced: float(2.5)
 float(1.5)
"#,
    );
}

/// Verifies prepending into the empty `[]` placeholder retires its null tag, which made every
/// value read back as `NULL`, for local, conditionally empty and by-reference receivers.
#[test]
fn test_array_unshift_onto_an_empty_array_replaces_the_null_tag() {
    assert_tagged_output(
        r#"<?php
function show($label, $xs) { echo $label, ":"; foreach ($xs as $x) { echo " "; var_dump($x); } }
function prepend(array &$xs, int $v) { array_unshift($xs, $v); }
$i = []; array_unshift($i, 7, 8); $i[] = 9; show("int", $i);
$b = []; array_unshift($b, $argc > 0, $argc > 5); show("bool", $b);
$c = []; if ($argc > 5) { $c = [1, 2]; } array_unshift($c, 3); show("conditional", $c);
$l = []; for ($n = 0; $n < 6; $n++) { array_unshift($l, count($l)); } show("loop", $l);
$r = []; prepend($r, 5); show("reference", $r);
"#,
        r#"int: int(7)
 int(8)
 int(9)
bool: bool(true)
 bool(false)
conditional: int(3)
loop: int(5)
 int(4)
 int(3)
 int(2)
 int(1)
 int(0)
reference: int(5)
"#,
    );
}

/// Verifies callable arrays keep one descriptor reference per slot. Their tag makes the deep free
/// release every slot, so an unretained copy would be freed twice and an untagged one leaked.
#[test]
fn test_array_splice_and_reverse_own_their_callable_descriptors() {
    assert_tagged_output(
        r#"<?php
function calls($xs) { foreach ($xs as $f) { echo $f("ab"), " "; } echo "\n"; }
$a = [strlen(...), strtoupper(...)]; array_splice($a, 1, 1, strrev(...)); calls($a);
$p = "-"; $f = fn($s) => $s . $p;
$b = [fn($s) => $p . $s, fn($s) => $s]; $r = array_splice($b, 0, 1, $f); calls($b); calls($r); calls([$f]);
$c = [fn($s) => $s . $p]; array_splice($c, 0, 0, [fn($s) => $p . $s]); calls($c);
$d = [fn($s) => $s . $p, fn($s) => $p . $s]; $q = array_reverse($d); unset($d); calls($q);
"#,
        r#"2 ba 
ab- ab 
-ab 
ab- 
-ab ab- 
-ab ab- 
"#,
    );
}

/// Pins the audited builtins that already tag their float and bool results.
#[test]
fn test_array_builtins_pass_tagged_float_and_bool_results_to_untyped_parameters() {
    assert_tagged_output(
        r#"<?php
function show($label, $xs) { echo $label, ":"; foreach ($xs as $x) { echo " "; var_dump($x); } }
$f = [1.5, 2.5]; $b = [$argc > 0, $argc > 5];
show("slice", array_slice($f, 1)); show("slice", array_slice($b, 1));
show("merge", array_merge($f, $f)); show("merge", array_merge([], $b));
show("pad", array_pad($f, 3, 9.5)); show("pad", array_pad($b, -3, $argc > 0));
show("fill", array_fill(0, 2, 9.5)); show("fill", array_fill(0, 2, $argc > 0));
foreach (array_chunk($f, 1) as $chunk) { show("chunk", $chunk); }
foreach (array_chunk($b, 1) as $chunk) { show("chunk", $chunk); }
show("values", array_values($f)); show("values", array_values($b));
show("column", array_column([["k" => 1.5], ["k" => 2.5]], "k"));
show("map", array_map(fn(int $x): float => $x + 0.5, [1, 2])); show("map", array_map(fn(int $x): bool => $x > 1, [1, 2]));
show("diff", array_diff($f, [1.5])); show("intersect", array_intersect($f, [1.5]));
show("filter", array_filter($f)); show("unique", array_unique($f));
show("union", $f + $f); show("spread", [...$b, ...$b]);
array_push($f, 3.5); show("push", $f); array_shift($f); show("shift", $f); rsort($f); show("rsort", $f);
array_push($b, $argc > 0); show("push", $b); array_pop($b); show("pop", $b);
"#,
        r#"slice: float(2.5)
slice: bool(false)
merge: float(1.5)
 float(2.5)
 float(1.5)
 float(2.5)
merge: bool(true)
 bool(false)
pad: float(1.5)
 float(2.5)
 float(9.5)
pad: bool(true)
 bool(true)
 bool(false)
fill: float(9.5)
 float(9.5)
fill: bool(true)
 bool(true)
chunk: float(1.5)
chunk: float(2.5)
chunk: bool(true)
chunk: bool(false)
values: float(1.5)
 float(2.5)
values: bool(true)
 bool(false)
column: float(1.5)
 float(2.5)
map: float(1.5)
 float(2.5)
map: bool(false)
 bool(true)
diff: float(2.5)
intersect: float(1.5)
filter: float(1.5)
 float(2.5)
unique: float(1.5)
 float(2.5)
union: float(1.5)
 float(2.5)
spread: bool(true)
 bool(false)
 bool(true)
 bool(false)
push: float(1.5)
 float(2.5)
 float(3.5)
shift: float(2.5)
 float(3.5)
rsort: float(3.5)
 float(2.5)
push: bool(true)
 bool(false)
 bool(true)
pop: bool(true)
 bool(false)
"#,
    );
}

/// Verifies `array_chunk()`, `array_pad()` and `array_values()` retain the closures they copy. Each
/// source is released before the copy is called, which used to run a freed descriptor.
#[test]
fn test_array_chunk_pad_and_values_own_their_callable_descriptors() {
    assert_tagged_output(
        r#"<?php
function calls($label, $xs) { echo $label, ":"; foreach ($xs as $f) { echo " ", $f("ab"); } echo "\n"; }
$p = "-";
$a = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $chunks = array_chunk($a, 2); unset($a); foreach ($chunks as $chunk) { calls("chunk", $chunk); }
$k = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $kept = array_chunk($k, 2, true); unset($k); foreach ($kept as $chunk) { calls("chunk keys", $chunk); }
foreach (array_chunk([strlen(...), strrev(...)], 1) as $chunk) { calls("chunk static", $chunk); }
$b = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $f = fn($s) => $p . $p; $padded = array_pad($b, 5, $f); unset($b); calls("pad", $padded); calls("pad value", [$f]);
$c = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $left = array_pad($c, -4, $f); calls("pad left", $left); calls("pad source", $c);
$n = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $same = array_pad($n, 2, $f); unset($n); calls("pad none", $same);
calls("pad empty", array_pad([], 2, fn($s) => $s . $p));
calls("pad static", array_pad([strlen(...)], 3, strrev(...)));
$h = ["x" => fn($s) => $s . $p, "y" => fn($s) => $p . $s]; $values = array_values($h); unset($h); calls("values", $values);
calls("values static", array_values(["x" => strlen(...), "y" => strrev(...)]));
"#,
        r#"chunk: ab- -ab
chunk: ab
chunk keys: ab- -ab
chunk keys: ab
chunk static: 2
chunk static: ba
pad: ab- -ab ab -- --
pad value: --
pad left: -- ab- -ab ab
pad source: ab- -ab ab
pad none: ab- -ab ab
pad empty: ab- ab-
pad static: 2 ba ba
values: ab- -ab
values static: 2 ba
"#,
    );
}

/// Verifies the other builtins that copy callable slots into a list or a hash retain them too.
#[test]
fn test_array_copies_of_callables_survive_their_released_source() {
    assert_tagged_output(
        r#"<?php
function calls($label, $xs) { echo $label, ":"; foreach ($xs as $f) { echo " ", $f("ab"); } echo "\n"; }
$p = "-";
$a = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $merged = array_merge($a, $a); unset($a); calls("merge", $merged);
$b = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $combined = array_combine(["a", "b", "c"], $b); unset($b); calls("combine", $combined);
$r = [["k" => fn($s) => $s . $p], ["k" => fn($s) => $p . $s]]; $column = array_column($r, "k"); unset($r); calls("column", $column);
$c = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $slice = array_slice($c, 1, 2, true); unset($c); calls("slice keys", $slice);
$d = [fn($s) => $s . $p, fn($s) => $p . $s, fn($s) => $s]; $reversed = array_reverse($d, true); unset($d); calls("reverse keys", $reversed);
calls("merge static", array_merge([strlen(...)], [strrev(...)]));
"#,
        r#"merge: ab- -ab ab ab- -ab ab
combine: ab- -ab ab
column: ab- -ab
slice keys: -ab ab
reverse keys: ab -ab ab-
merge static: 2 ba
"#,
    );
}
