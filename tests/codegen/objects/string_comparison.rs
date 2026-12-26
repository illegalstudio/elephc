//! Purpose:
//! Verifies loose comparison between objects and strings through `__toString()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected output of every fixture is the output of the PHP interpreter.
//! - The converted string takes part in PHP's numeric-string comparison, not a byte comparison.
//! - Fixtures with a throwing or state-changing `__toString()` also check heap balance.

use crate::support::*;

/// All loose operators compare statically typed objects and strings in both operand orders.
#[test]
fn test_object_string_comparison_typed_operands() {
    let source = r#"<?php
class A { function __construct(private string $v = 'x') {} function __toString(): string { return $this->v; } }
class P { public int $n = 1; }
enum S: string { case X = 'x'; }
function b(bool $v): string { return $v ? 'T' : 'F'; }
function c(A $a, string $s): void {
    echo b($a == $s), b($s == $a), b($a != $s), b($s != $a), ' ';
    echo b($a < $s), b($a <= $s), b($a > $s), b($a >= $s), ' ';
    echo b($s < $a), b($s <= $a), b($s > $a), b($s >= $a), ' ';
    echo $a <=> $s, ' ', $s <=> $a, "\n";
}
function p(P $a, string $s): void {
    echo b($a == $s), b($s == $a), b($a != $s), b($a < $s), b($a > $s), b($s < $a), b($s >= $a), ' ', $a <=> $s, ' ', $s <=> $a, "\n";
}
function e(S $a, string $s): void {
    echo b($a == $s), b($s == $a), b($a != $s), b($a < $s), b($a > $s), b($s < $a), b($s >= $a), "\n";
}
function n(?A $a, string $s): void { echo b($a == $s), b($a < $s), b($a > $s), ' ', $a <=> $s, "\n"; }
c(new A, 'x'); c(new A, 'y'); c(new A, 'a'); c(new A('10'), '1e1'); c(new A('9'), '10'); c(new A(''), '');
p(new P, 'x'); e(S::X, 'x');
n(new A, 'x'); n(null, 'x'); n(null, '');
var_dump(new A('t') == 't', 't' . '' <=> new A('u'));
"#;
    assert_eq!(compile_and_run(source), r#"TTFF FTFT FTFT 0 0
FFTT TTFF FFTT -1 1
FFTT FFTT TTFF 1 -1
TTFF FTFT FTFT 0 0
FFTT TTFF FFTT -1 1
TTFF FTFT FTFT 0 0
FFTFTTF 1 -1
FFTFFFF
TFF 0
FTF -1
TFF 0
bool(true)
int(-1)
"#);
}

/// Mixed operands, boxed searches, `min()`/`max()` and `switch` use the same conversion.
#[test]
fn test_object_string_comparison_mixed_operands() {
    let source = r#"<?php
class A { function __construct(private string $v = 'x') {} function __toString(): string { return $this->v; } }
class P { public int $n = 1; }
function b(bool $v): string { return $v ? 'T' : 'F'; }
function m(mixed $a, mixed $s): void {
    echo b($a == $s), b($s == $a), b($a != $s), b($a < $s), b($a <= $s), b($a > $s), b($a >= $s), ' ', $a <=> $s, ' ', $s <=> $a, "\n";
}
function l(mixed $a, string $s): void { echo b($a == $s), b($s == $a), b($a < $s), b($s < $a), ' ', $a <=> $s, "\n"; }
function o(A $a, mixed $s): void { echo b($a == $s), b($s == $a), b($a < $s), b($s < $a), ' ', $a <=> $s, "\n"; }
m(new A, 'x'); m(new A, 'y'); m('w', new A); m(new A('10'), '1e1'); m(new P, 'x'); m('x', new P); m(1, 2); m('9', '10');
l(new A, 'x'); l(new A, 'y'); l('x', 'x'); l(new P, 'x'); o(new A, 'x'); o(new A, 'b'); o(new A, null);
var_dump(in_array('x', [1, new A], false), array_search(new A('q'), ['p', 'q', 3]));
function mm(mixed $a, mixed $b): void { var_dump(min($a, $b) instanceof A, max($a, $b) instanceof A, max([$a, $b]) instanceof A); }
mm('b', new A('a')); mm('b', new A('c'));
function sw(mixed $v): string { switch ($v) { case 'a': return 'a'; case 'x': return 'hit'; default: return 'none'; } }
echo sw(new A), sw(new A('z')), sw(new P), "\n";
"#;
    assert_eq!(compile_and_run(source), r#"TTFFTFT 0 0
FFTTTFF -1 1
FFTTTFF -1 1
TTFFTFT 0 0
FFTFFTT 1 -1
FFTTTFF -1 1
FFTTTFF -1 1
FFTTTFF -1 1
TTFF 0
FFTF -1
TTFF 0
FFFT 1
TTFF 0
FFFT 1
FFFT 1
bool(true)
int(1)
bool(true)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
hitnonenone
"#);
}

/// An exception from `__toString()` is catchable and observes stores made before the comparison.
#[test]
fn test_object_string_comparison_propagates_exceptions() {
    let source = r#"<?php
class T { function __toString(): string { throw new RuntimeException('no string'); } }
class A { function __toString(): string { return 'x'; } }
function t(callable $f): void { try { $f(); echo 'unreached'; } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; } }
function mk(): T { return new T; }
function ty(T $a, string $s): void {
    try { echo $a == $s; echo 'bad'; } catch (RuntimeException $e) { echo 'eq ', $e->getMessage(), "\n"; }
    try { echo $s != $a; echo 'bad'; } catch (RuntimeException $e) { echo 'ne ', $e->getMessage(), "\n"; }
    try { echo $a < $s; echo 'bad'; } catch (RuntimeException $e) { echo 'lt ', $e->getMessage(), "\n"; }
    try { echo $s >= $a; echo 'bad'; } catch (RuntimeException $e) { echo 'ge ', $e->getMessage(), "\n"; }
    try { echo $a <=> $s; echo 'bad'; } catch (RuntimeException $e) { echo 'cmp ', $e->getMessage(), "\n"; }
}
function mi(mixed $a, mixed $s): void {
    $seen = 0;
    try { $seen = 1; $r = $a == $s; $seen = 2; } catch (RuntimeException $e) { echo 'eq ', $seen, "\n"; }
    try { $seen = 3; $r = $a < $s; $seen = 4; } catch (RuntimeException $e) { echo 'lt ', $seen, "\n"; }
    try { $seen = 5; $r = $s <=> $a; $seen = 6; } catch (RuntimeException $e) { echo 'cmp ', $seen, "\n"; }
    try { $seen = 7; $a > $s; $seen = 8; } catch (RuntimeException $e) { echo 'gt ', $seen, "\n"; }
    try { $seen = 9; $r = min($a, $s); $seen = 10; } catch (RuntimeException $e) { echo 'min ', $seen, "\n"; }
    try { $seen = 11; $r = in_array($a, [$s]); $seen = 12; } catch (RuntimeException $e) { echo 'in ', $seen, "\n"; }
    try { $seen = 13; switch ($a) { case $s: $seen = 14; } } catch (RuntimeException $e) { echo 'switch ', $seen, "\n"; }
}
ty(new T, 'x'); mi(new T, 'x');
t(fn() => mk() == str_repeat('a', 3)); t(fn() => str_repeat('a', 3) < mk());
for ($i = 0; $i < 300; $i++) { try { $z = mk() <=> str_repeat('ab', $i); } catch (RuntimeException $e) {} }
echo "done\n";
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"eq no string
ne no string
lt no string
ge no string
cmp no string
eq 1
lt 3
cmp 5
gt 7
min 9
in 11
switch 13
no string
no string
done
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `__toString()` runs once per comparison and may replace the variables being compared.
#[test]
fn test_object_string_comparison_runs_side_effects() {
    let source = r#"<?php
class C { public static int $n = 0; public static string $log = '';
  function __toString(): string { self::$n++; global $g; $g .= '!'; return 'x'; } }
$g = 'g';
function f(C $c, mixed $m): void { global $g;
  $before = C::$n; $r = $c == 'x'; echo C::$n - $before;
  $before = C::$n; $c < 'x'; echo C::$n - $before;
  $before = C::$n; $r = $m <=> 'x'; echo C::$n - $before, $g, "\n"; }
$c = new C; f($c, $c);
for ($i = 0, $k = 0; $i < 5; $i++) { if ($c <= 'x') { $k++; } } echo $k, C::$n, $g, "\n";
class R { public function __construct(public mixed $t) {} }
class W { function __toString(): string { global $o; $o = str_repeat('new', 5); return 'old'; } }
$o = str_repeat('ol', 1) . 'd'; $w = new W; var_dump($w <= 'old');
function g(mixed $w): void { global $o; $o = 'o' . strrev('dl'); $o < $w; $o = 'o' . strrev('dl'); $w > $o; echo $o, "\n"; }
g($w);
class H { public static mixed $v = null; public static mixed $w = null; }
class Z { function __toString(): string { H::$v = null; H::$w = 'q' . strrev('q'); return 'zz'; } }
H::$v = new Z; H::$w = 'z' . strrev('z'); var_dump(H::$v == H::$w, H::$v);
H::$v = new Z; H::$w = 'z' . strrev('z'); var_dump(H::$w <=> H::$v, H::$v);
H::$v = new Z; H::$w = 'z' . strrev('z'); var_dump(H::$v < H::$w, H::$w);
class F { public ?Closure $f = null; function __toString(): string { ($this->f)(); return 'ff'; } }
function cl(mixed $x, mixed $s): void { if ($x instanceof F) { $x->f = function () use (&$x, &$s) { $x = 1; $s = strrev('yy'); }; } $r = $x == $s; var_dump($x, $s); }
function cm(mixed $x, mixed $s): void { if ($x instanceof F) { $x->f = function () use (&$x, &$s) { $x = 1; $s = strrev('yy'); }; } $r = $x <=> $s; var_dump($x, $s); }
cl(new F, 'f' . strrev('f')); cm(new F, 'f' . strrev('f'));
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"111g!!!
58g!!!!!!!!
bool(true)
newnewnewnewnew
bool(true)
NULL
int(0)
NULL
bool(false)
string(2) "qq"
int(1)
string(2) "yy"
int(1)
string(2) "yy"
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Temporary operands and converted strings are released on normal and exceptional paths.
#[test]
fn test_object_string_comparison_releases_temporaries() {
    let source = r#"<?php
class T { public function __construct(private bool $t) {} function __toString(): string { if ($this->t) { throw new RuntimeException('s'); } return 'x' . strtolower('Y'); } }
function mk(bool $t): T { return new T($t); }
function mx(bool $t): mixed { return $t ? new T(true) : new T(false); }
function ms(int $n): mixed { return $n > 100 ? 1 : str_repeat('x', $n); }
function run(bool $t, mixed $m): int {
    $hits = 0;
    try { if (mk($t) == str_repeat('x', 3)) $hits++; } catch (RuntimeException $e) { $hits++; }
    try { if (str_repeat('x', 3) < mk($t)) $hits++; } catch (RuntimeException $e) { $hits++; }
    try { $hits += mk($t) <=> str_repeat('x', 3); } catch (RuntimeException $e) { $hits++; }
    try { if (mx($t) != ms(2)) $hits++; } catch (RuntimeException $e) { $hits++; }
    try { if (ms(2) >= mx($t)) $hits++; } catch (RuntimeException $e) { $hits++; }
    try { $hits += mx($t) <=> ms(4); } catch (RuntimeException $e) { $hits++; }
    try { if ($m == ms(1)) $hits++; } catch (RuntimeException $e) { $hits++; }
    try { if ($m < 'z') $hits++; } catch (RuntimeException $e) { $hits++; }
    return $hits;
}
function main(): void { for ($i = 0; $i < 20; $i++) { echo run($i % 2 == 0, new T($i % 3 == 0)), ' '; } }
main();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"8 5 7 6 7 5 8 5 7 6 7 5 8 5 7 6 7 5 8 5 "#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `==` applies the conversion to array elements and object properties, and a nested exception
/// observes the stores made before the comparison.
#[test]
fn test_object_string_comparison_inside_containers() {
    let source = r#"<?php
class T { function __toString(): string { throw new RuntimeException('deep'); } }
class C { public static int $n = 0; function __toString(): string { self::$n++; return 'x'; } }
class Box { public function __construct(public mixed $v) {} }
function arr(array $a, array $b): bool { return $a == $b; }
function box(Box $a, Box $b): bool { return $a == $b; }
$n = C::$n;
var_dump(arr([1, new C], [1, 'x']), arr(['x'], [new C]), arr([new C], ['y']), C::$n - $n);
$n = C::$n;
var_dump(box(new Box(new C), new Box('x')), box(new Box('q'), new Box(new C)), C::$n - $n);
$step = 0;
try { $step = 1; $r = arr([str_repeat('a', 2), new T], [str_repeat('a', 2), 'x']); $step = 2; } catch (RuntimeException $e) { echo $e->getMessage(), $step, "\n"; }
try { $step = 3; $r = [new T] == [strrev('ab')]; $step = 4; } catch (RuntimeException $e) { echo $e->getMessage(), $step, "\n"; }
try { $step = 5; $r = box(new Box(strrev('ab')), new Box(new T)); $step = 6; } catch (RuntimeException $e) { echo $e->getMessage(), $step, "\n"; }
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"bool(true)
bool(true)
bool(false)
int(3)
bool(true)
bool(false)
int(2)
deep1
deep3
deep5
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An exception from `__toString()` releases the boxes, strings and arrays that `min()` and
/// `max()` compare, in every call form.
#[test]
fn test_object_string_selection_releases_operands_when_it_throws() {
    let source = r#"<?php
class T { function __construct(private string $m) {} function __toString(): string { throw new RuntimeException($this->m); } }
function mo(string $m): mixed { return new T($m); }
function pick(mixed $o, string $s): void {
    for ($i = 0; $i < 3; $i++) {
        try { echo min($o, $s . $i); } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
        try { echo max($s . $i, $o); } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
        try { echo max($s . $i, $s . 'b', $o, true); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
    }
}
function temporaries(string $s): void {
    try { echo min(mo('tmp'), strrev($s)); } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
    try { echo max([mo('list'), strrev($s)]); } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
    try { echo min(['k' => mo('hash'), 'l' => strrev($s)]); } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
    $kept = [mo('local'), strrev($s)];
    try { echo max($kept); } catch (RuntimeException $e) { echo $e->getMessage(), count($kept), "\n"; }
}
pick(new T('sel'), 'z' . strrev('ay'));
temporaries('ab'); temporaries('cd');
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "sel sel sel\nsel sel sel\nsel sel sel\n\
tmp list hash local2\ntmp list hash local2\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `min()` and `max()` keep comparing the values they received when `__toString()` replaces
/// the variables that held them.
#[test]
fn test_object_string_selection_survives_replaced_operands() {
    let source = r#"<?php
class G { public ?Closure $f = null; function __toString(): string { ($this->f)(); return 'f' . strrev('f'); } }
function r(mixed $a, mixed $b): void {
    if ($a instanceof G) { $a->f = function () use (&$a, &$b) { $b = str_repeat('q', 9); $a = 1; }; }
    echo max($a, $b), ' ', $b, "\n";
}
r(new G, 'z' . strrev('z')); r(new G, 'z' . strrev('y'));
class S { public static mixed $o = null; }
class K { function __toString(): string { S::$o = str_repeat('new', 5); return 'k' . strrev('k'); } }
function g(mixed $k): void {
    S::$o = 'z' . strrev('z'); echo max($k, S::$o), ' ';
    S::$o = 'b' . strrev('z'); echo min(S::$o, $k), ' ';
    S::$o = 'z' . strrev('z'); echo max('a', $k, S::$o), ' ', S::$o, "\n";
}
g(new K); g(new K); S::$o = null;
function v(array $arr): void {
    $q = $arr[1];
    if ($q instanceof G) { $q->f = function () use (&$arr) { $arr = [str_repeat('q', 9), 2]; }; }
    echo max($arr), count($arr), "\n";
    $q->f = null;
}
v(['z' . strrev('z'), new G, 'a' . strrev('b')]); v(['z' . strrev('y'), new G, 'a' . strrev('c')]);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "zz qqqqqqqqq\nzy qqqqqqqqq\n\
zz bz zz newnewnewnewnew\nzz bz zz newnewnewnewnew\nzz2\nzy2\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The first `__toString()` may leave another object in the string operand. If the conversion of
/// that object throws, the first converted string is released.
#[test]
fn test_object_string_comparison_releases_the_first_string_when_the_second_throws() {
    let source = r#"<?php
class T { function __toString(): string { throw new RuntimeException('second'); } }
class F { public ?Closure $f = null; function __toString(): string { ($this->f)(); return 'f' . strrev('f'); } }
function refs(mixed $a, mixed $b): void {
    if ($a instanceof F) { $a->f = function () use (&$b) { $b = new T; }; }
    if ($b instanceof F) { $b->f = function () use (&$a) { $a = new T; }; }
    try { var_dump($a == $b); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
}
for ($i = 0; $i < 3; $i++) { refs(new F, 'f' . strrev('f')); refs('f' . strrev('f'), new F); }
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "second\n".repeat(6));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `==` between objects matches dynamic properties by name whatever their order, and an extra
/// property on either side makes them differ.
#[test]
fn test_object_equality_matches_dynamic_properties_by_name() {
    let source = r#"<?php
class N { private $z; function __construct(mixed $z) { $this->z = $z; } }
function f(int $n): void { $s1 = new stdClass; $s1->k1 = 1; $s1->k2 = "b"; $s1->{"5"} = [1]; $s2 = new stdClass; $s2->{"5"} = [1]; $s2->k2 = "b"; $s2->k1 = 1;
$c = 0; for ($i = 0; $i < $n; $i++) { if ($s1 == $s2) $c++; if (new N($i) == new N("$i")) $c++; if ([$s1] == [$s2]) $c++; } echo $c, "\n"; }
f($argc * 20);

$a = new stdClass; $a->x = 1; $b = new stdClass; $b->y = 1; $c = new stdClass; $c->x = 1; $c->y = 1;
$i = new stdClass; $i->{"5"} = 1; $j = new stdClass; $j->{"6"} = 1; $k = new stdClass; $k->{"5"} = "1";
echo json_encode([$a == $b, $a == $c, $c == $a, $i == $j, $i == $k, $a == $i]);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"60
[false,false,false,false,true,false]"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `in_array()` and `array_search()` keep scanning the array they received when `__toString()`
/// replaces the global variables that held the needle and the haystack, or throws.
#[test]
fn test_object_string_search_survives_replaced_globals() {
    let source = r#"<?php
class C { public string $r = "nn"; function __toString(): string { global $h, $s; $h = [str_repeat("w", 90), 1]; $s = str_repeat("v", 90); $z = [str_repeat("q", 9), str_repeat("u", 9), 7]; return $this->r; } }
class T { function __toString(): string { global $h; $h = [str_repeat("w", 90)]; throw new RuntimeException("t"); } }
function go(object $o): void { global $h, $s;
  $s = "x" . strrev("x"); $h = ["a", $o, "x" . strrev("x"), "k"]; echo in_array("k", $h) ? "y" : "n", " ";
  $h = ["a", $o, "x" . strrev("x"), "k"]; echo array_search("k", $h), " ";
  $h = ["p" => "a", "q" => $o, "r" => "x" . strrev("x"), "s" => "k"]; echo array_search("k", $h), " ";
  $h = ["p" => "a", "q" => $o, "r" => "x" . strrev("x"), "s" => "k"]; echo in_array("k", $h) ? "y" : "n", " ";
  $h = ["a", $o, "b", "x" . strrev("x")]; $s = "x" . strrev("x"); echo in_array($s, $h) ? "y" : "n", " ";
  $h = ["a", $o, "b", "x" . strrev("x")]; $s = "x" . strrev("x"); echo array_search($s, $h), " ";
  $h = ["a" . strrev("a"), "b" . strrev("b"), "x" . strrev("x")]; echo in_array($o, $h) ? "y" : "n", " ";
  $h = ["a" . strrev("a"), "b" . strrev("b"), "x" . strrev("x")]; echo array_search($o, $h) === false ? "f" : "t", " ";
}
for ($i = 0; $i < 3; $i++) { go(new C); try { go(new T); } catch (RuntimeException $e) { echo $e->getMessage(); }
 $h = ["bb", "x" . strrev("x")]; try { echo in_array(new T, $h); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; } }
$h = null; $s = null; unset($e);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"y 3 s y y 3 n f tt
y 3 s y y 3 n f tt
y 3 s y y 3 n f tt
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The same holds for a haystack read from a referenced local, a static or instance property,
/// and for objects nested inside the compared arrays.
#[test]
fn test_object_string_search_survives_replaced_places() {
    let source = r#"<?php
class C { public ?Closure $f = null; function __toString(): string { if ($this->f) ($this->f)(); return "nn"; } }
class S { public static array $h = []; public array $p = []; }
class D { function __construct(public S $s) {} function __toString(): string { S::$h = [str_repeat("w", 90)]; $this->s->p = [str_repeat("w", 91)]; $z = [str_repeat("q", 9), str_repeat("u", 9), 7]; return "nn"; } }
function loc(C $o): void { $h = ["a", $o, "x" . strrev("x"), "k"]; $o->f = function () use (&$h) { $h = [str_repeat("w", 90)]; $z = [str_repeat("q", 9), str_repeat("u", 9), 7]; };
 echo in_array("k", $h) ? "y" : "n", count($h); $h = ["a", $o, "x" . strrev("x"), "k"]; echo array_search("k", $h), count($h), " "; $o->f = null; }
function st(): void { $s = new S; $d = new D($s); S::$h = ["a", $d, "x" . strrev("x"), "k"]; echo in_array("k", S::$h) ? "y" : "n", count(S::$h); S::$h = ["a", $d, "k"]; echo array_search("k", S::$h);
 $s->p = ["a", $d, "x" . strrev("x"), "k"]; echo in_array("k", $s->p) ? "y" : "n", count($s->p), "\n"; }
function nest(D $d): void { S::$h = [["a", "z"], ["a" . strrev("a"), $d], "k"]; echo in_array("k", S::$h) ? "y" : "n"; S::$h = [["a", "z"], [$d, "y" . strrev("y")], ["k", "k"]]; $n = ["k", "k"]; echo array_search($n, S::$h), "\n"; }
for ($i = 0; $i < 3; $i++) { loc(new C); st(); nest(new D(new S)); }
S::$h = [];
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"y131 y12y1
y2
y131 y12y1
y2
y131 y12y1
y2
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Dynamic properties match by name wherever they were added, including the first and the last
/// one of the other object, and a missing or renamed property still makes the objects differ.
#[test]
fn test_object_equality_matches_reordered_dynamic_properties() {
    let source = r#"<?php
#[AllowDynamicProperties] class E { public $own = 1; }
function mk(string $class, array $names): object { $o = $class === "E" ? new E : new stdClass; foreach ($names as $n) { $o->{$n} = "v" . $n; } return $o; }
function both(object $a, object $b): string { return ($a == $b ? "y" : "n") . ($b == $a ? "y" : "n"); }
function setA(mixed $o, string $v): void { if ($o instanceof E) { unset($o->a); $o->a = $v; } elseif ($o instanceof stdClass) { unset($o->a); $o->a = $v; } }
foreach (["stdClass", "E"] as $class) {
    $a = mk($class, ["a", "b", "7", "c"]);
    echo both($a, mk($class, ["c", "a", "b", "7"]));
    echo both($a, mk($class, ["7", "c", "b", "a"]));
    echo both($a, mk($class, ["c", "b", "a", "7"]));
    echo both($a, mk($class, ["d", "a", "b", "7"]));
    echo both($a, mk($class, ["a", "b", "8", "c"]));
    echo both(mk($class, []), mk($class, []));
    $z = mk($class, ["c", "7", "b", "a"]); setA($z, "other"); echo both($a, $z);
    setA($z, "va"); echo both($a, $z), "\n";
}
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"yyyyyynnnnyynnyy
yyyyyynnnnyynnyy
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A string operand read from a global or a reference is read again after the object beside it
/// ran `__toString()`, for ordering and equality, and the converted string is released.
#[test]
fn test_object_string_comparison_reads_the_stored_operand_again() {
    let source = r#"<?php
class O { public function __toString(): string { global $s; $s = str_repeat("a", 1); return str_repeat("m", 1); } }
class A { public function __toString(): string { global $s; $s = str_repeat("a", 1); return str_repeat("a", 1); } }
class N { public function __toString(): string { global $s; $s = 7; return str_repeat("m", 1); } }
function run(): void {
    global $s;
    $z = fn(): mixed => str_repeat("z", 1);
    $s = $z(); echo var_export(new O() < $s, true), " ";
    $s = $z(); echo var_export($s > new O(), true), " ";
    $s = $z(); echo new O() <=> $s, " ";
    $s = $z(); echo $s <=> new O(), " ";
    $s = $z(); echo var_export(new A() == $s, true), " ";
    $s = $z(); echo var_export(new A() >= $s, true), " ";
    $s = $z(); echo new N() <=> $s, "\n";
}
$s = $argc > 0 ? str_repeat("z", 1) : 0;
run();
for ($i = 0; $i < 50; $i++) { $s = str_repeat("z", 1); $r = new O() < $s; }
echo var_export($r, true), " ", $s, "\n";
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "false false 1 -1 true true 1\nfalse a\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A statically typed string reference is read again after `__toString()` replaced it, and a
/// conditionally bound operand keeps its tag while its storage address is computed.
#[test]
fn test_object_string_comparison_rereads_typed_references() {
    let source = r#"<?php
class O { public static ?Closure $f = null; function __toString(): string { (self::$f)(); return str_repeat("m", 1); } }
function order(string &$s): void {
    O::$f = function () use (&$s) { $s = str_repeat("a", 1); };
    $o = new O;
    $s = str_repeat("z", 1); echo var_export($o < $s, true), " ";
    $s = str_repeat("z", 1); echo var_export($s > $o, true), " ";
    $s = str_repeat("z", 1); echo $o <=> $s, " ", $s, "\n";
}
function equal(string &$s, string $to): void {
    O::$f = function () use (&$s, $to) { $s = $to; };
    $o = new O;
    $s = str_repeat("q", 1); echo var_export($o == $s, true), " ";
    $s = str_repeat("q", 1); echo var_export($s == $o, true), " ";
    $s = str_repeat("q", 1); echo var_export($s != $o, true), " ", $s, "\n";
}
function aliases(): void {
    $a = str_repeat("z", 1);
    $b = &$a;
    O::$f = function () use (&$a) { $a = str_repeat("m", 1); };
    echo var_export(new O == $b, true), "\n";
}
function conditional(mixed $init, bool $bind): void {
    $src = $init;
    if ($bind) { $s = &$src; } else { $s = $init; }
    O::$f = function () {};
    $o = new O;
    echo var_export($o < $s, true), " ", var_export($s < $o, true), " ", var_export($s == $o, true), "\n";
}
$v = str_repeat("z", 1);
order($v);
equal($v, "m");
equal($v, "a");
aliases();
conditional(str_repeat("z", 1), true);
conditional(str_repeat("z", 1), false);
conditional(str_repeat("a", 1), true);
O::$f = null;
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"false false 1 a
true true false m
false false true a
true
true false false
true false false
false true false
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Array elements and properties compared with an object are read again after `__toString()`
/// reassigns them, for ordering and equality, and a throwing method leaks neither entry.
#[test]
fn test_object_string_comparison_rereads_nested_entries() {
    let source = r#"<?php
class C {
    public function __construct(private Closure $f, private string $r = 'm') {}
    public function __toString(): string { ($this->f)(); return $this->r; }
}
class P { public $p; }
function t(): void {
    $s = 'a';
    $set = function () use (&$s) { $s = 'z'; };
    $arr = [&$s];
    var_dump([new C($set)] <=> $arr);
    $s = 'a';
    var_dump($arr <=> [new C($set)]);
    $s = 'a';
    var_dump([new C($set)] < $arr);
    $s = 'a';
    var_dump([new C($set, 'z')] == $arr);
    $s = 'a';
    $h = ['k' => &$s];
    var_dump(['k' => new C($set)] <=> $h);
    $s = 'a';
    var_dump([[new C($set)]] <=> [[&$s]]);
    $x = new P;
    $y = new P;
    $x->p = new C(function () use ($y) { $y->p = 'z'; });
    $y->p = 'a';
    var_dump($x <=> $y);
    $x->p = new C(function () use ($y) { $y->p = 'z'; }, 'z');
    $y->p = 'a';
    var_dump($y == $x);
    $x->p = new C(function () { throw new Exception('stop'); });
    $y->p = str_repeat('a', 3);
    try {
        var_dump($x <=> $y);
    } catch (Exception $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        var_dump([str_repeat('a', 3)] == [$x->p]);
    } catch (Exception $e) {
        echo $e->getMessage(), "\n";
    }
}
t();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"int(-1)
int(1)
bool(true)
bool(true)
int(-1)
int(-1)
int(-1)
bool(true)
stop
stop
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `__toString()` that removes an earlier dynamic property, named or integer-like, does not
/// change which property `==` and ordering read again.
#[test]
fn test_object_comparison_rereads_a_property_by_name() {
    let out = compile_and_run(
        r#"<?php
class M { public function __construct(public stdClass $t, public string $drop) {} public function __toString(): string { $d = $this->drop; unset($this->t->$d); return "m"; } }
function mk($v) { $o = new stdClass; $o->a = 1; $o->{"7"} = 2; $o->p = $v; return $o; }
foreach (["a", "7"] as $drop) {
  $r = mk("z"); $l = mk(new M($r, $drop)); echo $l <=> $r, " ";
  $r = mk("z"); $l = mk(new M($r, $drop)); var_export($l < $r); echo " ";
  $r = mk("m"); $l = mk(new M($r, $drop)); var_export($l == $r); echo " ";
  $l = mk("z"); $r = mk(new M($l, $drop)); echo $l <=> $r, " ";
  $l = mk("m"); $r = mk(new M($l, $drop)); var_export($l == $r); echo "\n";
}
"#,
    );
    assert_eq!(out, concat!(
        "-1 true true 1 true\n",
        "-1 true true 1 true\n",
    ));
}

/// An internal class whose comparison throws, here `FFI`, leaves no temporary box behind, both
/// for a direct comparison and for the `__toString()` probe inside arrays.
#[test]
fn test_caught_throwing_class_comparison_leaks_nothing() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function cmp(mixed $a, mixed $b): void { try { echo $a < $b; } catch (FFI\Exception $e) { echo "."; } }
$f = FFI::cdef("");
for ($i = 0; $i < 3; $i++) { cmp($f, "x"); cmp("x", $f); cmp([$f], ["x"]); cmp(["x"], [$f]); }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "............");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A number beside an object or Closure is read again after the conversion notice reached an
/// error handler that changed it, for every operator and operand order.
#[test]
fn test_comparison_reads_a_number_again_after_the_conversion_notice() {
    let out = compile_and_run(
        r#"<?php
function h($t, $m) { global $n; echo "N "; $n = 0; return true; }
set_error_handler("h");
class O {}
class S { function __toString() { global $s; $s = 'a'; return 'a'; } }
function show($x) { var_export($x); echo " "; }
function obj(): mixed { return new O; }
$o = obj();
// numbers, both operand orders and every operator
$n = 2; $r = &$n; show($o < $n);
$n = 2; show($o <= $n);
$n = 2; show($o > $n);
$n = 2; show($o >= $n);
$n = 2; show($n < $o);
$n = 2; show($n > $o);
$n = 2; show($o <=> $n);
$n = 2; show($n <=> $o);
$n = 2; show($o == $n);
$n = 2; show($n == $o);
$n = 2; show($o != $n);
echo "\n";
$f = 2.5;
$n = 2.5; show($o < $n); $n = 2.5; show($o == $n); echo "\n";
// strings, both orders
$s = 'z'; show((new S) == $s); $s = 'z'; show($s == new S); $s = 'z'; show((new S) < $s); $s = 'z'; show($s < new S); $s = 'z'; show((new S) <=> $s); $s = 'z'; show($s <=> new S); $s='z'; show((new S) != $s); echo "\n";
"#,
    );
    assert_eq!(out, "N false N false N true N true N true N false N 1 N -1 N false N false N true \nN false N false \ntrue true false false 0 0 false \n");
}

/// `eval()` reads a variable again too, after `__toString()` or the conversion notice.
#[test]
fn test_eval_comparison_reads_a_variable_again() {
    let out = compile_and_run(
        r#"<?php
$code = 'class S { function __toString() { global $s; $s = "a"; return "a"; } } class O {}
function h($t, $m) { global $n; echo "N "; $n = 0; return true; } set_error_handler("h");
function show($x) { echo is_bool($x) ? ($x ? "T " : "F ") : "$x "; }
$s = "z"; show((new S) == $s); $s = "z"; show($s == (new S)); $s = "z"; show((new S) < $s); $s = "z"; show($s < (new S)); $s = "z"; show((new S) <=> $s); $s = "z"; show($s <=> (new S)); $s="z"; show((new S) != $s); $s="z"; show((new S) <= $s); $s="z"; show((new S) > $s); echo "\n";
function local() { $t = "z"; $r = &$t; $o = new class { public $ref; function __toString() { $this->ref = "a"; return "a"; } }; $o->ref = &$t; show($o == $t); $t = "z"; show($t == $o); echo "\n"; }
$o = new O; $n = 2; show($o < $n); $n = 2; show($n < $o); $n = 2; show($o <=> $n); $n = 2; show($o == $n); $n = 2; show($n > $o); $n = 2; show($o >= $n); echo "\n";
$a = ["k" => "z"]; class P { function __toString() { global $a; $a["k"] = "a"; return "a"; } } show((new P) == $a["k"]); echo "\n";';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "T T F F 0 0 F T F \nN F N T N 1 N F N F N T \nF \n");
}

/// An enum case beside a variable number converts to nothing: PHP's ordering table places it,
/// without a conversion notice, in compiled comparisons, `sort()` and `eval()`.
#[test]
fn test_enum_case_beside_a_variable_number_is_not_converted() {
    let out = compile_and_run(
        r#"<?php
function h(int $t, string $m): bool { echo "N "; return true; }
set_error_handler("h");
enum E { case A; }
function obj(): mixed { return E::A; }
function b($x): void { echo is_bool($x) ? ($x ? "T " : "F ") : "$x "; }
$o = obj();
$n = 2; $r = &$n; b($o < $n); b($o > $n); b($n < $o); b($o == $n); b($o <=> $n); b($n <=> $o); echo "\n";
$f = 0.5; $q = &$f; b($o <=> $f); b($f >= $o); echo "\n";
$m = 2; $a = [E::A, &$m]; sort($a); echo $a[0] === E::A ? "enum-first" : "enum-last", "\n";
$m = 2; $a = [&$m, E::A]; rsort($a); echo $a[0] === E::A ? "enum-first" : "enum-last", "\n";
$code = 'enum F { case A; } $o = F::A; $n = 2; echo ($o < $n ? "T " : "F "), ($n < $o ? "T " : "F "), ($o <=> $n), " ", ($n <=> $o), " ", ($o == $n ? "T" : "F"), "\n";';
eval($argc > 0 ? $code : '');"#,
    );
    assert_eq!(out, "F F F F 1 1 \n1 F \nenum-last\nenum-first\nF F 1 1 F\n");
}
