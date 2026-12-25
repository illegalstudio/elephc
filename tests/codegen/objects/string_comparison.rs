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
