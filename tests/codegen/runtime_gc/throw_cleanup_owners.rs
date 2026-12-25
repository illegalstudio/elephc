//! Purpose:
//! Regression tests for values an expression already built when a later part of it throws.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Each fixture checks stdout against PHP 8.5, which includes destructor order, and requires
//!   a clean `--heap-debug` leak summary.
//! - php-src frees the arguments a call already evaluated first to last, and frees a partially
//!   built array literal with the elements it holds.

use crate::support::*;

/// Asserts a heap-debug run printed `expected` and ended without live blocks.
fn assert_clean_run(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A later argument that throws releases the arguments already evaluated first to last, for
/// functions, methods, static methods, constructors and nested calls (issue #2837).
#[test]
fn test_throwing_argument_releases_earlier_arguments_in_order() {
    let source = r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
function boom() { throw new Exception("boom"); }
function take($a, $b, $c, $d = null) {}
function mk(string $n): D { return new D($n); }
class K { public function m($a, $b, $c) {} public static function s($a, $b, $c) {} }
class KC { public function __construct($a, $b, $c) {} }
function nest($a, $b) { return $a; }
try { take(new D("1"), mk("2"), new D("3"), boom()); } catch (Exception $e) { echo "caught\n"; }
try { (new K())->m(new D("4"), new D("5"), boom()); } catch (Exception $e) { echo "caught\n"; }
try { K::s(new D("6"), nest(new D("7"), new D("8")), boom()); } catch (Exception $e) { echo "caught\n"; }
try { take(new D("9"), nest(new D("10"), boom()), new D("11")); } catch (Exception $e) { echo "caught\n"; }
try { new KC(new D("12"), new D("13"), boom()); } catch (Exception $e) { echo "caught\n"; }
echo "end\n";
"#;
    assert_clean_run(
        source,
        "d1\nd2\nd3\ncaught\nd4\nd5\ncaught\nd8\nd6\nd7\ncaught\nd10\nd9\ncaught\nd12\nd13\ncaught\nend\n",
    );
}

/// An array literal item that throws releases the array built so far with the items it holds,
/// for plain, nested and spread literals, an item that throws first, and a mixed operator's
/// `TypeError` (issue #2836).
#[test]
fn test_throwing_array_literal_item_releases_the_partial_array() {
    let source = r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
function boom() { throw new Exception("boom"); }
function mk(string $n): D { return new D($n); }
function run(mixed $m): void {
    $tail = [new D("t")];
    try { $x = [new D("1"), boom()]; } catch (Exception $e) { echo "caught\n"; }
    try { $x = [boom(), new D("never")]; } catch (Exception $e) { echo "caught\n"; }
    try { $x = [mk("2"), [new D("3"), mk("4")], new D("5"), boom()]; } catch (Exception $e) { echo "caught\n"; }
    try { $x = [new D("6"), $m * 2]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $x = [new D("7"), ...$tail, new D("8"), boom()]; } catch (Exception $e) { echo "caught\n"; }
    try { $x = ["a" => new D("9"), "c" => boom()]; } catch (Exception $e) { echo "caught\n"; }
    unset($tail);
    $ok = [new D("11"), mk("12")];
    echo count($ok), "\n";
}
run([1]);
echo "end\n";
"#;
    assert_clean_run(
        source,
        "d1\ncaught\ncaught\nd2\nd3\nd4\nd5\ncaught\nd6\nUnsupported operand types: array * int\n\
         d7\nd8\ncaught\nd9\ncaught\ndt\n2\nd11\nd12\nend\n",
    );
}

/// A callback that throws through `array_map` releases the result the runtime helper already
/// built: the boxed-value, string and object helpers over lists and over hashes (issue #2899).
#[test]
fn test_throwing_array_map_callback_releases_the_partial_result() {
    let source = r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
function wrap(mixed $x): array {
    if (is_array($x)) { throw new TypeError("refused"); }
    return ["v" => "value " . $x];
}
function mkstr(int $x): string {
    if ($x > 1) { throw new Exception("str"); }
    return str_repeat("s", $x + 2);
}
function mkobj(int $x): D {
    if ($x > 1) { throw new Exception("obj"); }
    return new D("m" . $x);
}
try { array_map("wrap", ["a", [1]]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_map(fn($x) => wrap($x), ["b", [2]]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_map("mkstr", [1, 2]); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$f = $argc > 0 ? "mkstr" : "strtoupper";
try { array_map($f, [1, 2]); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
try { array_map("mkobj", [1, 2]); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
try { array_map("mkobj", ["a" => 1, "b" => 2]); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
try { array_map("mkstr", ["a" => 1, "b" => 2]); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$ok = array_map("mkobj", [0, 1]);
echo count($ok), "\n";
unset($ok);
echo "end\n";
"#;
    assert_clean_run(
        source,
        "refused\nrefused\nstr\nstr\ndm1\nobj\ndm1\nobj\nstr\n2\ndm0\ndm1\nend\n",
    );
}

/// An owned left operand of `+ - * <` survives a right operand that throws only as a published
/// owner, so the unwinder releases it (issue #2866). Mixed operands produce boxed results.
#[test]
fn test_throwing_right_operand_releases_an_owned_left_operand() {
    let source = r#"<?php
function boom(): int { throw new Exception("boom"); }
function run(mixed $b, int $n): void {
    try { $x = ($b * $n) + boom(); } catch (Exception $e) { echo "caught\n"; }
    try { $x = ($b + $b) - boom(); } catch (Exception $e) { echo "caught\n"; }
    try { $x = ($b - $n) * boom(); } catch (Exception $e) { echo "caught\n"; }
    try { $x = ($b * $n) < boom(); } catch (Exception $e) { echo "caught\n"; }
    try { $x = str_repeat("1", $n) + boom(); } catch (Exception $e) { echo "caught\n"; }
    $x = ($b * $n) + $n;
    echo $x, "\n";
    // Left operands a later pass may narrow back to raw integers, parked across a call that
    // can warn: the parking must stay balanced whichever representation survives.
    for ($i = 0; $i < 4; $i++) { $r = ($n * 23) % str_repeat("2", 2); }
    echo $r, "\n";
    for ($i = 0; $i < 4; $i++) { $r = ($b * 23) % str_repeat("2", 2); }
    echo $r, "\n";
    for ($i = 0; $i < 4; $i++) { $r = max($b, $i) % str_repeat("2", 2); }
    echo $r, "\n";
    for ($i = 0; $i < 4; $i++) { $r = min($i & 7, $n, 5) - strlen(str_repeat("2", $i)); }
    echo $r, "\n";
    for ($i = 0; $i < 4; $i++) { $m = $i & 7; $r = (++$m) % str_repeat("2", 2); }
    echo $r, "\n";
}
run(2, 3);
echo "end\n";
"#;
    let expected = "caught\ncaught\ncaught\ncaught\ncaught\n9\n3\n2\n3\n0\n4\nend\n";
    assert_clean_run(source, expected);
    without_ir_opt(|| assert_clean_run(source, expected));
}

/// Argument release order survives the IR passes that copy instructions under new ids: the
/// bounded-counter loop versioning in `count_up` clones the owner pushes of its body, which
/// must keep their release anchors so the optimized and unoptimized builds both free first to
/// last. (The inliner only splices destructor-free bodies, where the order is unobservable.)
#[test]
fn test_throwing_argument_order_survives_instruction_copying_passes() {
    let source = r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
function boom() { throw new Exception("boom"); }
function take($a, $b, $c) {}
function down(int $n): int {
    if ($n === 0) { take(new D("1"), new D("2"), boom()); return 0; }
    return down($n - 1);
}
function count_up(mixed $limit): void {
    for ($i = 0; $i < $limit; $i++) {
        if ($i === 2) { take(new D("3"), new D("4"), boom()); }
    }
}
try { down(3); } catch (Exception $e) { echo "caught\n"; }
try { count_up($argc + 4); } catch (Exception $e) { echo "caught\n"; }
echo "end\n";
"#;
    let expected = "d1\nd2\ncaught\nd3\nd4\ncaught\nend\n";
    assert_clean_run(source, expected);
    without_ir_opt(|| assert_clean_run(source, expected));
}

/// Mixed arithmetic whose right operand is a throwing call returning a numeric union keeps
/// its owned temporaries balanced (the shapes reported in issue #2865).
#[test]
fn test_throwing_union_operand_in_mixed_arithmetic_stays_balanced() {
    let source = r#"<?php
function num(int $x): int|float { if ($x > 0) { throw new Exception("num"); } return 1.5; }
function run(mixed $b, int $n): void {
    try { $x = $b + num($n); } catch (Exception $e) { echo "caught\n"; }
    try { $x = ($b * 2) - max($b, num($n)); } catch (Exception $e) { echo "caught\n"; }
    try { $x = abs($b) * num($n) + 1; } catch (Exception $e) { echo "caught\n"; }
    echo $b + num(0), "\n";
}
run(2, 3);
echo "end\n";
"#;
    assert_clean_run(source, "caught\ncaught\ncaught\n3.5\nend\n");
}

/// A comparator that throws out of `usort` unwinds through the merge sort, whose scratch is
/// published in a cleanup record (part of issue #2767): the array keeps its original order,
/// repeated throws stay balanced, and a later sort still completes. The scratch lives outside
/// the PHP heap, so its release is asserted by the emitter unit test in `merge_sort.rs`.
#[test]
fn test_throwing_usort_comparator_unwinds_through_the_merge_sort() {
    let source = r#"<?php
function cmp(int $x, int $y): int { throw new Exception("cmp"); }
$a = array_reverse(range(1, 4000));
for ($i = 0; $i < 3; $i++) {
    try { usort($a, "cmp"); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
echo $a[0], " ", $a[3999], "\n";
usort($a, fn($x, $y) => $x <=> $y);
echo $a[0], " ", $a[3999], "\n";
"#;
    assert_clean_run(source, "cmp\ncmp\ncmp\n4000 1\n1 4000\n");
}

/// Arguments already evaluated are released in parameter order whatever order named
/// arguments were written in, and a value built inside a later argument (a partial array
/// literal, a parked `+` operand) is released after the arguments before it. Spreads and
/// variadic named entries keep source order. Expected output is PHP 8.5's.
#[test]
fn test_throwing_argument_release_follows_parameter_order() {
    let source = r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n} "; } }
function boom() { throw new Exception("boom"); }
function aboom(): array { throw new Exception("boom"); }
function take($a = null, $b = null, $c = null, $d = null) {}
function vtake($a, ...$rest) {}
function arr(string $n): array { return [new D($n)]; }
function t(string $label, callable $f) { echo "$label: "; try { $f(); } catch (Exception $e) { echo "caught"; } echo "\n"; }
t("lit", fn() => take(new D("1"), [new D("2"), boom()]));
t("lit2", fn() => take(new D("1"), [new D("2"), new D("2b"), boom()], new D("x")));
t("plus", fn() => take(new D("3"), arr("4") + aboom()));
t("named", fn() => take(c: new D("3"), a: new D("1"), b: boom()));
t("named2", fn() => take(d: new D("4"), b: new D("2"), a: new D("1"), c: boom()));
t("mixed", fn() => take(new D("1"), d: new D("4"), c: new D("3"), b: boom()));
t("spread", fn() => take(...[new D("1"), new D("2"), boom()]));
t("spread2", fn() => take(new D("1"), ...[new D("2"), boom()]));
t("varnamed", fn() => vtake(new D("1"), new D("2"), x: new D("3"), y: boom()));
t("nested", fn() => take(new D("1"), take(new D("2"), new D("3"), boom())));
echo "end\n";
"#;
    let expected = "lit: d1 d2 caught\nlit2: d1 d2 d2b caught\nplus: d3 d4 caught\nnamed: d1 d3 caught\nnamed2: d1 d2 d4 caught\nmixed: d1 d3 d4 caught\nspread: d1 d2 caught\nspread2: d1 d2 caught\nvarnamed: d1 d2 d3 caught\nnested: d2 d3 d1 caught\nend\n";
    assert_clean_run(source, expected);
    without_ir_opt(|| assert_clean_run(source, expected));
}

/// A constructor that throws inside an array literal releases the items already built:
/// `object_new` declares only its allocation, so the literal must still treat it as a window
/// that can unwind (issue #2836).
#[test]
fn test_throwing_constructor_item_releases_the_partial_array() {
    let source = r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
class Boom { public function __construct() { throw new Exception('ctor'); } }
function f(array $a) {}
try { $x = [new D("1"), new Boom()]; } catch (Exception $e) { echo "caught\n"; }
try { f([new D("2"), new Boom()]); } catch (Exception $e) { echo "caught\n"; }
try { $y = [[], new Boom()]; } catch (Exception $e) { echo "caught\n"; }
echo "end\n";
"#;
    let expected = "d1\ncaught\nd2\ncaught\ncaught\nend\n";
    assert_clean_run(source, expected);
    without_ir_opt(|| assert_clean_run(source, expected));
}
