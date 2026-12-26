//! Purpose:
//! Ownership tests for object/string comparisons: temporary text, receivers and borrowed operands.
//!
//! Called from:
//! - `cargo test --test codegen_tests_runtime` through Rust's test harness.
//!
//! Key details:
//! - Every program runs under `--heap-debug`, so a leak, a double free or a read through a freed
//!   operand fails the test.

use crate::support::*;

/// Runs `source` under heap debugging and requires `expected` stdout and a clean leak summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies temporary receivers, boxes and converted strings are released on every surface.
#[test]
fn test_object_string_comparison_temporaries_are_released() {
    assert_clean(
        r##"<?php
class N { public $v; function __construct($v) { $this->v = $v; } function __toString(): string { return $this->v . "c"; } }
function m($x): mixed { return $x; }
$s = $argc > 0 ? "abc" : "x"; $h = 0;
for ($i = 0; $i < 200; $i++) {
    if (new N("ab") == $s) $h++;
    if ($s . $i == new N("ab")) $h++;
    if (new N("ab") < $s . "d") $h++;
    if (m(new N("ab")) == m($s)) $h++;
    if (m($s . "d") > m(new N("ab"))) $h++;
    if ((new N("ab") <=> $s) === 0) $h++;
    if ([new N("ab")] == [$s]) $h++;
    if (in_array($s, [new N("x"), new N("ab")])) $h++;
    if (array_search(new N("ab"), ["k" . $i => $s]) === "k" . $i) $h++;
    switch (new N("ab")) { case $s . "z": break; case $s: $h++; }
    if ((string) max(m(new N("ab")), $s . "d") === "abcd") $h++;
}
unset($i);
echo $h;"##,
        r##"2000"##,
    );
}

/// Verifies operands owned by a comparison are released when `__toString()` throws.
#[test]
fn test_object_string_comparison_unwind_releases_operands() {
    assert_clean(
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
"##,
    );
}

/// Verifies a `__toString()` that replaces the receiver, the string or the searched array does not
/// leave the comparison reading freed storage.
#[test]
fn test_object_string_comparison_survives_operand_replacement() {
    assert_clean(
        r##"<?php
class K { public $id; function __construct($i){$this->id=$i;}
 function __toString(): string { global $o, $t, $arr, $mo; $t = "changed" . $this->id; $arr = []; $o = null; $mo = null; $junk = []; for ($i=0;$i<50;$i++) $junk[] = str_repeat("z", $i % 20 + 1); return "abc" . $this->id; }
 function __destruct() { echo "~", $this->id, "\n"; } }
function m($x): mixed { return $x; }
$t = "abc" . $argc; $o = new K(1);
var_dump($o == "abc" . $argc);
$o = new K(1); $t = "abc" . $argc; var_dump($o < "abd" . $argc);
$mo = m(new K(1)); $k = m("abc" . $argc); var_dump($mo == $k);
$mo = m(new K(1)); $k = m("abc" . $argc); var_dump($mo <=> $k);
$arr = [new K(9), new K(1)]; var_dump(in_array("abc" . $argc, $arr));
$arr = ["p" . $argc => new K(9), "q" . $argc => "abc" . $argc]; var_dump(array_search("abc" . $argc, $arr));
class V { function __toString(): string { global $needle, $hay; $needle = "zz"; $hay = [1]; $j = []; for ($i=0;$i<50;$i++) $j[] = "abc" . $i; return "nope"; } }
$needle = "abc" . $argc; $hay = [new V, "abc" . $argc]; var_dump(in_array($needle, $hay));
$pre = "x" . ($argc + 1) . (new K(7) == "abc7" ? "Y" : "N") . $argc; echo $pre, "\n";
for ($i = 0, $h = 0; $i < 1000; $i++) { if (new class { function __toString(): string { return "r" . rand(1, 1); } } == "r1") $h++; }
echo $h, "\n";"##,
        r##"~1
bool(true)
~1
bool(true)
~1
bool(true)
~1
int(0)
~9
~1
bool(true)
~9
string(2) "q1"
bool(true)
~7
x2Y1
1000
"##,
    );
}

/// Verifies arrays, objects and boxed values stay readable when `__toString()` overwrites the
/// variables they were read from in the middle of a comparison or search.
/// PHP reads such a variable live, so the reference values come from by-value parameters.
#[test]
fn test_object_string_comparison_survives_container_replacement() {
    assert_clean(
        r##"<?php
class K { public $id; function __construct($i) { $this->id = $i; }
  function __toString(): string { global $left, $right, $text, $list; $id = $this->id; $left = null; $right = null; $list = []; $text = null; $junk = []; for ($i = 0; $i < 60; $i++) $junk[] = str_repeat("z", $i % 24 + 1); return "abc" . $id; } }
class Box { public $v; public $w = 5; function __construct($v) { $this->v = $v; } }
function m($x): mixed { return $x; }
$n = $argc; $s = "abc" . $n; $text = null;
$left = [new K(1), 5, "t" . $n]; $right = [$s, 5, "t" . $n]; echo $left == $right ? "t" : "f";
$left = ["a" => new K(1), "b" => "t" . $n]; $right = ["b" => "t" . $n, "a" => $s]; echo $right == $left ? "t" : "f";
$left = new Box(new K(1)); $right = new Box($s); echo $left == $right ? "t" : "f";
$left = m([[new K(1)], "u" . $n]); $right = m([[$s], "u" . $n]); echo $left == $right ? "t" : "f";
$left = m(new K(1)); $right = m("abb" . $n); echo max($left, $right), " ";
$left = m("zz" . $n); $right = m(new K(1)); echo min($left, $right), " ";
$list = ["x" . $n, new K(3), new K(1), "tail" . $n]; echo array_search("tail" . $n, $list), " ";
$list = [new K(3), $n + 4, "tail" . $n]; echo in_array("tail" . $n, $list) ? "t" : "f";
$left = m([new K(3), "tail" . $n]); echo in_array("tail" . $n, $left) ? "t" : "f";
switch (m(new K(1))) { case "no" . $n: echo "no"; break; case "abc" . $n: echo " case"; }"##,
        r##"ttttabc1 abc1 3 tt case"##,
    );
}

/// Verifies a temporary object `switch` subject is released on the matching edge, on the
/// default edge and when a label comparison throws, and survives a label that replaces the
/// property it was read from.
#[test]
fn test_object_switch_subjects_are_released() {
    assert_clean(
        r#"<?php
class N { public $v; function __construct($v) { $this->v = $v; } function __toString(): string { global $holder; $holder->v = null; if ($this->v === "bad") { throw new Exception("boom"); } return $this->v . "c"; } }
class Holder { public mixed $v = null; }
function m($x): mixed { return $x; }
$s = "ab"; $hits = 0;
for ($i = 0; $i < 10; $i++) {
    $holder = new Holder;
    switch (new N($s)) { case $s . "z": break; case $s . "c": $hits++; }
    switch (m(new N($s))) { case $s . "z": break; default: $hits++; }
    $holder->v = new N($s);
    switch ($holder->v) { case $s . "z": break; case $s . "c": $hits++; }
    try { switch (new N("bad")) { case $s . "z": break; } } catch (Exception $e) { $hits++; }
    unset($e);
}
echo $hits;
"#,
        "40",
    );
}

/// Verifies a single-array `min()`/`max()` keeps its array until the last `__toString()` returned,
/// and releases it when one throws.
#[test]
fn test_single_array_selection_releases_its_array() {
    assert_clean(
        r##"<?php
class X { function __toString(): string { throw new Exception("boom"); } }
class T { public $v; function __construct($v) { $this->v = $v; } function __toString(): string { return $this->v; } }
class H { public array $a = []; }
function mk(string $z): array { return ["a" . $z, new X, $z . "last"]; }
function mh(string $z): array { return ["p" => "a" . $z, "q" => new X, "r" => $z . "last"]; }
function mx(string $z): mixed { return mk($z); }
function text($v): string { return is_string($v) ? $v : "obj"; }
$z = $argc > 0 ? "z" : "y"; $h = new H;
for ($i = 0; $i < 20; $i++) {
  foreach ([0, 1, 2, 3, 4, 5, 6] as $k) {
    try {
      if ($k == 0) { max(mk($z)); } elseif ($k == 1) { min(mh($z)); } elseif ($k == 2) { max(["a" . $z, new X, $z . "t"]); }
      elseif ($k == 3) { min(["k" => $z . "a", "l" => new X]); } elseif ($k == 4) { $l = [$z . "a", new X]; max($l); }
      elseif ($k == 5) { $h->a = mk($z); max($h->a); } else { $l = mk($z); min($l); }
      echo "none";
    } catch (Exception $e) { if ($i == 0) echo $e->getMessage(); }
  }
  $r = max(["a" . $z, new T("b" . $z), $z . "last"]) . min(["p" => "m" . $z, "q" => new T("a" . $z), "r" => $z . "x"]);
  $w = [$z . "1", new T("b"), $z . "2"]; $r .= text(max($w)) . text(min($w)) . count($w);
}
unset($l, $w, $e, $h->a); echo $r, "\n";"##,
        "boomboomboomboomboomboomboomzlastazz2obj3\n",
    );
}

/// Verifies a temporary object subject is destroyed when the switch ends, on fall-through, `break`,
/// `continue N`, `return` and `throw`.
#[test]
fn test_switch_destroys_its_subject_after_the_body() {
    assert_clean(
        r##"<?php
class D { public $s; function __construct($s) { $this->s = $s; } function __toString(): string { return $this->s; } function __destruct() { echo "[d]"; } }
$t = $argc > 0 ? "a" : "z";
switch (new D("a")) { case "x": echo "x"; break; case $t: echo "a"; case "z": echo "fall"; break; default: echo "def"; } echo "|";
switch (new D("q")) { case $t: break; } echo "none|";
switch (new D("q")) { case $t: break; default: echo "def"; } echo "|";
function f($v, $t) { switch (new D($v)) { case $t: return "ret" . $v; default: throw new Exception("t" . $v); } }
echo f("a", $t), "|"; try { f("u", $t); } catch (Exception $e) { echo $e->getMessage(); } unset($e); echo "|";
foreach ([1, 2, 3] as $n) { switch (new D("k" . $n)) { case "k1": echo 1; continue 2; case "k2": echo 2; break 2; default: echo "?"; } } echo "|";
switch (new D("a")) { case $t: switch (new D("b")) { case "b": echo "in"; } echo "out"; } echo "\n";"##,
        "afall[d]|[d]none|def[d]|[d]reta|[d]tu|1[d]2[d]|in[d]out[d]\n",
    );
}

/// Verifies the subject lifetime across generators, `try`, `finally`, `goto` and throwing
/// destructors or conversions.
#[test]
fn test_switch_subject_outlives_nested_control_flow() {
    assert_clean(
        r##"<?php
class D { public $s; function __construct($s) { $this->s = $s; } function __toString(): string { return $this->s; } function __destruct() { echo "[", $this->s, "]"; } }
class F { function __toString(): string { return "f"; } function __destruct() { throw new Exception("late"); } }
class B { function __toString(): string { throw new Exception("boom"); } function __destruct() { echo "[b]"; } }
function m($x): mixed { return $x; }
$t = $argc > 0 ? "a" : "z";
function g($t) { switch (new D("a")) { case $t: yield 1; echo "mid"; yield 2; break; default: yield 3; } yield 4; }
foreach (g($t) as $v) echo $v; echo "|";
foreach (g($t) as $v) { echo $v; break; } unset($v); echo "|";
$gen = g($t); echo $gen->current(); unset($gen); echo "|";
try { switch (new F) { case "f": echo "body"; } echo "no"; } catch (Exception $e) { echo $e->getMessage(); } unset($e); echo "|";
try { switch (new B) { case $t: echo "x"; default: echo "y"; } } catch (Exception $e) { echo $e->getMessage(); } unset($e); echo "|";
function h($t) { switch (m(new D("a"))) { case $t: try { return "r"; } finally { echo "in"; } } }
echo h($t), "|";
switch (m(new D("a"))) { case $t: try { throw new Exception("c"); } catch (Exception $e) { echo $e->getMessage(); } unset($e); echo "after"; } echo "|";
try { switch (new D("a")) { case $t: switch ("b") { case $t . "": break; default: throw new Exception("deep"); } } } catch (Exception $e) { echo $e->getMessage(); } unset($e); echo "|";
for ($i = 0; $i < 3; $i++) { switch (new D("q" . $i)) { case "q1": continue 2; default: echo $i; break; } echo "+"; } unset($i); echo "|";
switch (new D("a")) { case $t: echo "g"; goto done; } echo "never"; done: echo "|";
switch (new D("n")) { } echo "|";
$f = fn($t) => match (true) { default => $t }; switch ($f(new D("a"))) { case $t: echo "cl"; } echo "\n";"##,
        "1mid2[a]4|1[a]|1[a]|bodylate|[b]boom|in[a]r|cafter[a]|[a]deep|0[q0]+[q1]2[q2]+|g[a]|[n]|cl[a]\n",
    );
}

/// Verifies the optimizer neither turns a switch into code that destroys the subject before the
/// body, nor moves the statements after the switch in front of the destructor.
#[test]
fn test_switch_rewrites_keep_the_subject_alive() {
    assert_clean(
        r##"<?php
class D { public $s; function __construct($s) { $this->s = $s; } function __toString(): string { return $this->s; } function __destruct() { echo "[", $this->s, "]"; } }
function run(string $t): void {
    switch (new D("a")) { default: echo "only"; } echo "|";
    switch (new D("a")) { case "x": default: echo "xdef"; } echo "|";
    switch (new D("a")) { case "x": echo 1; break; case "y": echo 2; break; default: echo "dd"; } echo "tail|";
    switch (new D("a")) { case $t: echo 1; break; default: echo 2; } echo "tail|";
    switch ([new D("a")]) { case [$t]: echo "arr"; } echo "|";
}
run($argc > 0 ? "a" : "z");"##,
        "only[a]|xdef[a]|dd[a]tail|1[a]tail|arr[a]|",
    );
}

/// Verifies string and array subjects are released, and survive a label that replaces the property
/// they were read from.
#[test]
fn test_switch_releases_string_and_array_subjects() {
    assert_clean(
        r##"<?php
class A { function __toString(): string { global $o; $o->p = "gone" . $o->p; $o->q = ["gone"]; return "no"; } }
class O { public string $p = ""; public array $q = []; }
function text(string $t): string { return $t . "x"; }
function items(string $t): array { return [$t . "x"]; }
function label(): array { global $o; $o->q = ["gone" . $o->p]; return ["zz"]; }
$t = $argc > 0 ? "a" : "z"; $o = new O;
for ($i = 0; $i < 3; $i++) {
    switch (text($t)) { case "ax": echo 1; }
    switch (text($t)) { case "b": echo 1; break; case "ax": echo 2; break; default: echo 3; }
    switch (items($t)) { case ["ax"]: echo 1; }
    switch ([$t . "x"]) { case [$t]: echo 1; break; case [$t . "x"]: echo 2; break; default: echo 3; }
    $o->p = $t . "x"; $o->q = [$t . "x"];
    switch ($o->p) { case new A: echo 1; break; case "ax": echo 2; break; default: echo 3; }
    $o->q = [$t . "x"];
    switch ($o->q[0]) { case new A: echo 1; break; case $t . "x": echo 2; break; default: echo 3; }
    $o->q = [$t . "x"];
    switch ($o->q) { case label(): echo 1; break; case [$t . "x"]: echo 2; break; default: echo 3; }
}"##,
        "121222212122221212222",
    );
}
