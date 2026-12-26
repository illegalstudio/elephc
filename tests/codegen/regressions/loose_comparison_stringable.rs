//! Purpose:
//! Regressions for loose comparison between a string and an object with `__toString()`.
//!
//! Called from:
//! - The codegen integration harness.
//!
//! Key details:
//! - Covers `==`, `!=`, `switch`, `in_array()`, `array_search()` and nested containers, with the
//!   object held in a `mixed` value or a typed parameter.
//! - Heap checks prove that converted strings are released on normal and throwing paths.
//! - The operands are built at run time, so no comparison is folded.

use super::*;

/// Every loose comparison route converts the object, in both operand orders, and a class
/// without `__toString()` stays unequal without an error.
#[test]
fn test_loose_comparison_converts_stringable_objects() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Nat { public function __toString(): string { return "nat"; } }
class Kid extends Nat {}
class Built { public function __construct(private string $s) {} public function __toString(): string { return strtoupper($this->s) . "!"; } }
class Num { public function __toString(): string { return "1" . "0"; } }
class None { public function __toString(): string { return ""; } }
class Plain { public string $s = "nat"; }
class Holder { public function __construct(public mixed $v) {} }
function b(bool $x): string { return $x ? "1" : "0"; }
function m(mixed $r, mixed $s): void {
    echo b($s == $r), b($r == $s), b($s != $r), b(in_array($s, [$r])), b(in_array($r, [$s])),
        b(in_array($s, [$r], true)), b([$s] == [$r]), b(new Holder($s) == new Holder($r)),
        json_encode(array_search($s, ["k" => $r]));
    switch ($r) { case $s: echo "S"; break; default: echo "D"; }
    echo "|";
}
function typed(Nat $n, string $s, array $a): void { echo b($n == $s), b($s != $n), b(in_array($s, $a)), "|"; }
$low = "na" . ($argc > 0 ? "t" : "");
m(new Nat(), $low); m(new Kid(), $low); m(new Kid(), "x" . $low); echo "\n";
m(new Built("q"), strtoupper("q") . "!"); m(new Num(), "1e1"); m(new None(), substr($low, 3)); echo "\n";
m(new Plain(), $low); m(function (): int { return 1; }, $low); echo "\n";
typed(new Kid(), $low, [new Plain(), new Nat()]); typed(new Nat(), "y", [1, "x"]);
echo b(in_array(strtolower("NA" . "T"), [new Built($low), new Built("nat"), new Nat()]));
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let hit = "11011011\"k\"S|";
    let miss = "00100000falseD|";
    assert_eq!(
        out.stdout,
        format!("{hit}{hit}{miss}\n{hit}{hit}{hit}\n{miss}{miss}\n101|010|1")
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An exception thrown by `__toString()` reaches the surrounding catch from every route, also
/// when the comparison result is unused, and releases the pending operands.
#[test]
fn test_loose_comparison_tostring_exception_is_caught() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Nat { public function __toString(): string { return "nat"; } }
class Boom { public function __toString(): string { throw new LogicException("boom"); } }
function eq(mixed $r, string $s): bool { return ("n" . $s) == $r; }
function in(mixed $r, string $s): bool { return in_array("n" . $s, [new Nat(), $r]); }
function search(mixed $r, string $s): mixed { return array_search("n" . $s, [$r, "x" . $s]); }
function nested(mixed $r, string $s): bool { return ["a" . $s, ["n" . $s]] == ["a" . $s, [$r]]; }
$b = new Boom();
foreach (["eq", "in", "search", "nested"] as $f) {
    for ($i = 0; $i < 3; $i++) {
        try { var_dump($f($b, "x" . $i)); } catch (LogicException $e) { echo $f, ":", $e->getMessage(), "|"; }
    }
}
try { "zz" == $b; echo "missed"; } catch (LogicException $e) { echo "1"; }
try { in_array("zz", [$b]); echo "missed"; } catch (LogicException $e) { echo "2"; }
try { array_search("zz", [$b]); echo "missed"; } catch (LogicException $e) { echo "3"; }
try { switch ($b) { case "q": echo "q"; } } catch (LogicException $e) { echo "4"; } finally { echo "f"; }
unset($b, $e);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let expected: String = ["eq", "in", "search", "nested"]
        .iter()
        .map(|name| format!("{name}:boom|").repeat(3))
        .collect();
    assert_eq!(out.stdout, format!("{expected}1234f"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `__toString()` may run arbitrary code during the comparison: assign to the other operand's
/// reference, change globals, or empty the array that is being searched.
#[test]
fn test_loose_comparison_tostring_side_effects() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Acts { public function __construct(private Closure $f) {} public function __toString(): string { ($this->f)(); return "new" . strlen("abc"); } }
class Bag { public array $list = []; public function __toString(): string { $this->list = []; echo "[ts]"; return str_repeat("z", 30); } }
class Counts { public function __toString(): string { global $n; $n++; return "w"; } }
function boxed(mixed $x): mixed { return $x; }
function refs(mixed $start): void {
    $v = $start;
    $o = new Acts(function () use (&$v) { $v = boxed("new" . strlen("abc")); });
    echo $v == $o ? 1 : 0; $v = boxed("old"); echo $o == $v ? 1 : 0; $v = boxed("old"); echo $o != $v ? 1 : 0, "|";
}
refs(boxed("old" . $argc));
$bag = new Bag();
$bag->list = ["pre" . $argc, $bag, "after" . $argc, "z" . $argc];
echo in_array("z" . $argc, $bag->list) ? 1 : 0, count($bag->list), "|";
$n = 1; $k = "w" == new Counts(); echo $n;
$n = 1; $k = in_array("w", [new Counts()]); echo $n;
$n = 1; $k = array_search("w", [new Counts()]); echo $n;
unset($bag);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "110|[ts]10|222");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
