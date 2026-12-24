//! Purpose:
//! End-to-end coverage for by-value `mixed` and untyped parameters: they bind the value their
//! argument had when it was evaluated, whatever a later argument, check or default writes.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` stdout.
//! - Each fixture replaces the argument's variable before the call, which used to free the box the
//!   parameter binds, and has to leave a clean `--heap-debug` summary.
//! - Values depend on `$argc` and pass through `mixed`, so nothing is bound at compile time.

use super::*;

/// Runs `source` with heap debugging and asserts its stdout and a leak-free exit.
fn assert_output_and_clean_heap(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The reported program, and every call form: positional, named, unpacked, constructor, method,
/// static, closure, first-class callable, string and array callable, `call_user_func`, nested, dynamic `new`.
#[test]
fn test_mixed_argument_survives_a_later_write_in_every_call_form() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function arr(mixed $v): array { return [$v]; }
function f(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function u($a, $b) { return json_encode([$a, $b]) . " "; }
class K { public $r; public function __construct(mixed $a, mixed $b) { $this->r = json_encode([$a, $b]) . " "; }
 public function m(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
 public static function s(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; } }
function g(int $n) {
 $x = mk($n); echo f($x, $x = mk(2)), "pos\n";
 $x = mk($n); echo u($x, $x = mk(2)), "untyped\n";
 $x = mk($n); echo f(a: $x, b: $x = mk(2)), "named\n";
 $x = mk($n); echo f(b: $x, a: $x = mk(2)), "named swapped\n";
 $x = mk($n); echo f($x, b: $x = mk(2)), "mix\n";
 $x = mk($n); echo f($x, ...[$x = mk(2)]), "static spread\n";
 $x = mk($n); echo f($x, ...arr($x = mk(2))), "dyn spread\n";
 $x = mk($n); echo u($x, ...arr($x = mk(2))), "dyn spread untyped\n";
 $x = mk($n); echo f(...[$x, $x = mk(2)]), "all spread\n";
 $x = mk($n); echo f(...["b" => $x, "a" => $x = mk(2)]), "assoc spread\n";
 $x = mk($n); $o = new K($x, $x = mk(2)); echo $o->r, "ctor\n";
 $x = mk($n); $o = new K(b: $x, a: $x = mk(2)); echo $o->r, "ctor named\n";
 $x = mk($n); echo $o->m($x, $x = mk(2)), "method\n";
 $x = mk($n); echo K::s($x, $x = mk(2)), "static method\n";
 $cl = function (mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; };
 $x = mk($n); echo $cl($x, $x = mk(2)), "closure\n";
 $x = mk($n); echo $cl(b: $x, a: $x = mk(2)), "closure named\n";
 $ar = fn($a, $b) => json_encode([$a, $b]) . " ";
 $x = mk($n); echo $ar($x, $x = mk(2)), "arrow untyped\n";
 $cap = function (mixed $a, mixed $b) use ($n) { return json_encode([$a, $b, $n]) . " "; };
 $x = mk($n); echo $cap($x, $x = mk(2)), "capture closure\n";
 $ff = f(...);
 $x = mk($n); echo $ff($x, $x = mk(2)), "fcc\n";
 $s = "f"; $x = mk($n); echo $s($x, $x = mk(2)), "string callable\n";
 $s = [$o, "m"]; $x = mk($n); echo $s($x, $x = mk(2)), "array callable\n";
 $x = mk($n); echo call_user_func("f", $x, $x = mk(2)), "cuf\n";
 $x = mk($n); echo (function (mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; })($x, $x = mk(2)), "iife\n";
 $cn = $n > 0 ? "K" : "Z"; $x = mk($n); $o = new $cn($x, $x = mk(2)); echo $o->r, "dynamic new\n";
 $x = mk($n); echo f($x, f($x, $x = mk(3))), "nested\n";
}
g($argc);
"#,
        r#"["12","1212"] pos
["12","1212"] untyped
["12","1212"] named
["1212","12"] named swapped
["12","1212"] mix
["12","1212"] static spread
["12","1212"] dyn spread
["12","1212"] dyn spread untyped
["12","1212"] all spread
["1212","12"] assoc spread
["12","1212"] ctor
["1212","12"] ctor named
["12","1212"] method
["12","1212"] static method
["12","1212"] closure
["1212","12"] closure named
["12","1212"] arrow untyped
["12","1212",1] capture closure
["12","1212"] fcc
["12","1212"] string callable
["12","1212"] array callable
["12","1212"] cuf
["12","1212"] iife
["12","1212"] dynamic new
["12","[\"12\",\"121212\"] "] nested
"#,
    );
}

/// Magic methods, `__invoke`, promoted and inherited constructors, interface dispatch, and a
/// generator bind the evaluated value too.
#[test]
fn test_mixed_argument_survives_a_later_write_through_dispatch() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function j(mixed $v) { return json_encode($v) . " "; }
class P { public $r; public function __construct(mixed $a, mixed $b) { $this->r = json_encode([$a, $b]) . " "; } public function __call($n, $a) { return json_encode($a) . " "; } public static function __callStatic($n, $a) { return json_encode($a) . " "; } public function __invoke(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; } }
class Q extends P { public function __construct(mixed $z, mixed $w) { parent::__construct($z, $z = $w); } }
class Pr { public function __construct(public mixed $a, public mixed $b) {} }
enum En { case A; public function m(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; } }
interface I { public function m(mixed $a, mixed $b); }
class I1 implements I { public function m(mixed $a, mixed $b) { return json_encode([$a, $b]) . " 1 "; } }
class I2 implements I { public function m(mixed $a, mixed $b) { return json_encode([$a, $b]) . " 2 "; } }
function mkI(int $n): I { return $n > 0 ? new I1 : new I2; }
function gen(mixed $a, mixed $b) { yield $a; yield $b; }
function g(int $n) {
 $o = new P(1, 2);
 $x = mk($n); echo $o->zork($x, $x = mk(2)), "__call\n";
 $x = mk($n); echo P::zork($x, $x = mk(2)), "__callStatic\n";
 $x = mk($n); echo $o($x, $x = mk(2)), "__invoke\n";
 $x = mk($n); $q = new Q($x, $x = mk(2)); echo $q->r, "parent ctor\n";
 $x = mk($n); $q = new Pr($x, $x = mk(2)); echo json_encode([$q->a, $q->b]), " promoted\n";
 $i = mkI($n); $x = mk($n); echo $i->m($x, $x = mk(2)), "interface\n";
 $x = mk($n); foreach (gen($x, $x = mk(2)) as $v) echo j($v); echo "generator\n";
}
g($argc);
"#,
        r#"["12","1212"] __call
["12","1212"] __callStatic
["12","1212"] __invoke
["12","1212"] parent ctor
["12","1212"] promoted
["12","1212"] 1 interface
"12" "1212" generator
"#,
    );
}

/// The same holds for locals, parameters, statics, globals, static properties, references,
/// properties and elements, and for writes made by a call, a capture or an alias.
#[test]
fn test_mixed_argument_survives_a_later_write_to_every_storage() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function arr(mixed $v): array { return [$v]; }
function f(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
class C { public static mixed $q; public static $uq; public mixed $p; public $up; }
$g = null;
function st(int $n) { static $x; 
 $x = mk($n); echo f($x, $x = mk(2)); $x = mk($n); echo f(b: $x, a: $x = mk(2)); $x = mk($n); echo f($x, ...arr($x = mk(2))), "static\n"; }
function gl(int $n) { global $g;
 $g = mk($n); echo f($g, $g = mk(2)); $g = mk($n); echo f(b: $g, a: $g = mk(2)); $g = mk($n); echo f($g, ...arr($g = mk(2))), "global\n"; }
function gs(int $n) { 
 $GLOBALS['g'] = mk($n); echo f($GLOBALS['g'], $GLOBALS['g'] = mk(2)), "GLOBALS\n"; }
function sp(int $n) { 
 C::$q = mk($n); echo f(C::$q, C::$q = mk(2)); C::$q = mk($n); echo f(b: C::$q, a: C::$q = mk(2)); C::$q = mk($n); echo f(C::$q, ...arr(C::$q = mk(2))), "sprop\n";
 C::$uq = mk($n); echo f(C::$uq, C::$uq = mk(2)); C::$uq = mk($n); echo f(b: C::$uq, a: C::$uq = mk(2)), "sprop untyped\n"; }
function rf(mixed &$r, int $n) { 
 $r = mk($n); echo f($r, $r = mk(2)); $r = mk($n); echo f(b: $r, a: $r = mk(2)); $r = mk($n); echo f($r, ...arr($r = mk(2))), "ref\n"; }
function pa(mixed $r) { echo f($r, $r = mk(2)), "param\n"; }
function pr(int $n) { $o = new C; 
 $o->p = mk($n); echo f($o->p, $o->p = mk(2)); $o->p = mk($n); echo f(b: $o->p, a: $o->p = mk(2)); $o->up = mk($n); echo f($o->up, $o->up = mk(2)), "prop\n";
 $e = [mk($n), 1]; echo f($e[0], $e[0] = mk(2)); $e = [mk($n), 1]; echo f(b: $e[0], a: $e[0] = mk(2)); $e = ["k" => mk($n), "z" => 1]; echo f($e["k"], $e["k"] = mk(2)), "elem\n"; }
function cap(int $n) { $x = mk($n); $c = function () use (&$x) { $x = mk(2); return 1; }; echo f($x, $c()), "byref capture\n";
 $x = mk($n); $y = &$x; echo f($x, $y = mk(2)), "alias\n";
 $x = mk($n); echo f($x, $x .= "z"); $x = mk($n); echo f($x, [$x = mk(2)]); $x = mk($n); echo f($x, $n > 0 ? ($x = mk(2)) : 1);$x = 5; $x = mk(0); echo f($x, $x++), "compound\n"; 
 foreach ([mk($n), mk(3)] as $v) echo f($v, $v = mk(2)); echo "foreach\n";
 $x = mk($n); echo f($x, extr($x)), "byref call\n"; }
function extr(mixed &$z) { $z = mk(4); return 1; }
function mo() { global $g; $g = mk(5); return 7; }
st($argc); gl($argc); gs($argc); sp($argc); $z = null; rf($z, $argc); pa(mk($argc)); pr($argc); cap($argc);
$g = mk($argc); echo f($g, mo()), "global by call\n";
$x = mk($argc); echo f($x, $x = mk(2)); $x = mk($argc); echo f(b: $x, a: $x = mk(2)); $x = mk($argc); echo f($x, ...arr($x = mk(2))), "top\n";
"#,
        r#"["12","1212"] ["1212","12"] ["12","1212"] static
["12","1212"] ["1212","12"] ["12","1212"] global
["12","1212"] GLOBALS
["12","1212"] ["1212","12"] ["12","1212"] sprop
["12","1212"] ["1212","12"] sprop untyped
["12","1212"] ["1212","12"] ["12","1212"] ref
["12","1212"] param
["12","1212"] ["1212","12"] ["12","1212"] prop
["12","1212"] ["1212","12"] ["12","1212"] elem
["12",1] byref capture
["12","1212"] alias
["12","12z"] ["12",["1212"]] ["12","1212"] [0,0] compound
["12","1212"] ["121212","1212"] foreach
["12",1] byref call
["12",7] global by call
["12","1212"] ["1212","12"] ["12","1212"] top
"#,
    );
}

/// Array, string, int and `mixed` locals, `array` / `?array` / `array|string` parameters, omitted
/// defaults, variadics and `func_get_args()` read the evaluated value.
#[test]
fn test_every_parameter_kind_reads_the_evaluated_value() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function arr(mixed $v): array { return [$v]; }
function j(mixed $v) { return json_encode($v) . " "; }
function f(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function ar(array $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function na(?array $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function un(array|string $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function it(iterable $a, mixed $b) { foreach ($a as $v) echo j($v); return j($b); }
function df(mixed $a = null, mixed $b = 1, mixed ...$r) { return json_encode([$a, $b, $r]) . " "; }
function va(mixed ...$r) { return json_encode($r) . " "; }
function fg($a) { return json_encode(func_get_args()) . " "; }
function bx(mixed $v): mixed { return $v; }
function go(int $n) {
 $x = [mk($n)]; echo f($x, $x = [mk(2)]); $x = [mk($n)]; echo f(b: $x, a: $x = [mk(2)]); $x = [mk($n)]; echo f($x, ...arr($x = [mk(2)])), "arr local\n";
 $x = str_repeat("a", $n); echo f($x, $x = str_repeat("b", $n)); $x = str_repeat("a", $n); echo f(b: $x, a: $x = str_repeat("b", $n)), "str local\n";
 $x = $n; echo f($x, $x = 7), "int local\n";
 $x = bx([mk($n)]); echo f($x, $x = bx(2)); $x = bx([mk($n)]); echo ar($x, $x = bx(2)); $x = bx([mk($n)]); echo ar(b: 1, a: $x), "mixed arr\n";
 $x = bx([mk($n)]); echo na($x, $x = bx(2)); $x = bx([mk($n)]); echo un($x, $x = bx(2)), "?array\n";
 $x = mk($n); echo df($x, $x = mk(2), $x = mk(3)), "defaults+variadic\n";
 $x = mk($n); echo va($x, $x = mk(2)); $x = mk($n); echo va(a: $x, b: $x = mk(2)); echo "", "variadic\n";
 $x = mk($n); echo fg($x, $x = mk(2)), "func_get_args\n";
 $x = $n > 0 ? mk($n) : null; echo f($x, $x = null), "to null\n";
}
go($argc);
"#,
        r#"[["12"],["1212"]] [["1212"],["12"]] [["12"],["1212"]] arr local
["a","b"] ["b","a"] str local
[1,7] int local
[["12"],2] [["12"],2] [["12"],1] mixed arr
[["12"],2] [["12"],2] ?array
["12","1212",["121212"]] defaults+variadic
["12","1212"] {"a":"12","b":"1212"} variadic
["12","1212"] func_get_args
["12",null] to null
"#,
    );
}

/// Another parameter's `__toString()` or an omitted `new` default can replace the variable of an
/// argument already evaluated, even when every argument is a plain variable read.
#[test]
fn test_mixed_argument_survives_user_code_run_while_binding() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function arr(mixed $v): array { return [$v]; }
$g = null;
class W { public static mixed $q; public function __toString(): string { global $g; $g = mk(3); self::$q = mk(4); return "W"; } }
class Evil { public function __construct() { global $g; $g = mk(5); W::$q = mk(5); } }
function box(mixed $v): mixed { return $v; }
function a1(mixed $a, string $b) { return json_encode([$a, $b]) . " "; }
function a2(string $b, mixed $a) { return json_encode([$a, $b]) . " "; }
function a3(mixed $a, object $o = new Evil()) { return json_encode([$a]) . " "; }
function a4(mixed $a, string ...$r) { return json_encode([$a, $r]) . " "; }
function a5($a, string $b) { return json_encode([$a, $b]) . " "; }
function a6(?string $a, string $b) { return json_encode([$a, $b]) . " "; }
function a7(mixed $a, object $o = new Evil(), mixed $c = 1) { return json_encode([$a, $c]) . " "; }
function go(int $n) { global $g; $w = box(new W());
 $g = mk($n); echo a1($g, $w); $g = mk($n); echo a1(b: $w, a: $g); $g = mk($n); echo a1(a: $g, b: $w), "a1\n";
 $g = mk($n); echo a2($w, $g); $g = mk($n); echo a2(a: $g, b: $w), "a2\n";
 $g = mk($n); echo a3($g); $g = mk($n); echo a3(a: $g), "a3\n";
 $g = mk($n); echo a4($g, $w); $g = mk($n); echo a4($g, ...[$w]), "a4\n";
 $g = mk($n); echo a5($g, $w), "a5\n";
 $g = mk($n); echo a6($g, $w); $g = mk($n); echo a6(b: $w, a: $g), "a6\n";
 $g = mk($n); echo a7($g); $g = mk($n); echo a7($g, c: $g); $g = mk($n); echo a7(c: $g, a: $g), "a7\n";
 $g = mk($n); echo a1($g, ...arr($w)), "a1 spread\n";
 W::$q = mk($n); echo a1(W::$q, $w); W::$q = mk($n); echo a3(W::$q); W::$q = mk($n); echo a4(W::$q, $w), "sprop\n";
}
go($argc);
"#,
        r#"["12","W"] ["12","W"] ["12","W"] a1
["12","W"] ["12","W"] a2
["12"] ["12"] a3
["12",["W"]] ["12",["W"]] a4
["12","W"] a5
["12","W"] ["12","W"] a6
["12",1] ["12","12"] ["12","12"] a7
["12","W"] a1 spread
["12","W"] ["12"] ["12",["W"]] sprop
"#,
    );
}

/// A throwing later argument or callee releases the pinned value, and a returned argument stays
/// alive on its own.
#[test]
fn test_throw_or_return_after_a_later_write_balances_the_argument() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function j(mixed $v) { return json_encode($v) . " "; }
function f(mixed $a, mixed $b) { return json_encode([$a, $b]) . " "; }
function boom(mixed &$x) { $x = "new" . mk(2); throw new Exception("boom"); }
function id(mixed $a, mixed $b) { return $a; }
function idb($a, $b) { return [$a, $b]; }
function rs(mixed $a, mixed $b): string { return $a; }
function th(mixed $a, mixed $b) { throw new Exception(json_encode([$a, $b])); }
function go(int $n) {
 $x = mk($n); try { echo f($x, boom($x)); } catch (Exception $e) { echo $e->getMessage(), " $x\n"; }
 $x = mk($n); try { echo f(b: $x, a: boom($x)); } catch (Exception $e) { echo $e->getMessage(), " $x\n"; }
 $x = mk($n); try { echo th($x, $x = mk(2)); } catch (Exception $e) { echo $e->getMessage(), " $x\n"; }
 $x = mk($n); $r = id($x, $x = mk(2)); $x = 1; echo j($r); $x = mk($n); $r = idb($x, $x = mk(2)); $x = 1; echo j($r);
 $x = mk($n); $r = rs($x, $x = mk(2)); $x = 1; echo j($r), "returns\n";
 $x = mk($n); $x = id($x, $x = mk(2)); echo j($x), "self\n";
 $x = mk($n); id($x, $x = mk(2)); for ($i = 0; $i < 3; $i++) { $x = mk($i + 1); echo f($x, $x = mk(2)); } echo "loop\n";
}
go($argc);
"#,
        r#"boom new1212
boom new1212
["12","1212"] 1212
"12" ["12","1212"] "12" returns
"12" self
["12","1212"] ["1212","1212"] ["121212","1212"] loop
"#,
    );
}

/// A callee that writes the caller's variable through a global, static property or reference keeps
/// its own parameter.
#[test]
fn test_callee_write_to_the_argument_variable_keeps_the_parameter() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function j(mixed $v) { return json_encode($v) . " "; }
$g = null;
class C { public static mixed $q; }
function f1(mixed $a) { global $g; $g = mk(3); return j($a); }
function f2(mixed $a, mixed &$b) { $b = mk(3); return j($a); }
function f3(mixed &$b, mixed $a) { $b = mk(3); return j($a); }
function f4(mixed $a) { C::$q = mk(3); return j($a); }
function f5(?string $a) { global $g; $g = mk(3); return j($a); }
function f6(mixed $a, mixed $c, mixed &$b) { $b = mk(3); return j([$a, $c]); }
function go(int $n) { global $g;
 $g = mk($n); echo f1($g), "body global\n";
 $g = mk($n); echo f5($g), "body global ?string\n";
 C::$q = mk($n); echo f4(C::$q), "body sprop\n";
 $x = mk($n); echo f2($x, $x), "byref after\n";
 $x = mk($n); echo f3($x, $x), "byref before\n";
 $x = mk($n); echo f2(b: $x, a: $x), "byref named\n";
 $x = mk($n); echo f6($x, 1, $x), "byref after2\n";
 $g = mk($n); echo f2($g, $g), "byref global\n";
}
go($argc);
"#,
        r#""12" body global
"12" body global ?string
"12" body sprop
"12" byref after
"12" byref before
"12" byref named
["12",1] byref after2
"12" byref global
"#,
    );
}

/// Builtins that take `mixed` values read the evaluated value too.
#[test]
fn test_builtin_mixed_argument_survives_a_later_write() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function j(mixed $v) { return json_encode($v) . " "; }
function go(int $n) {
 $x = mk($n); echo j(max($x, $x = mk(2)));
 $x = mk($n); echo j(str_replace($x, $x = "zz", "a12b"));
 $x = mk($n); echo j(in_array($x, [$x = "9"]));
 $x = mk($n); echo j([$x, $x = mk(2)]);
}
go($argc);
echo "\n";
"#,
        r#""1212" "azzb" false ["12","1212"] 
"#,
    );
}

/// A named by-reference argument keeps naming its variable when an omitted `new` default runs
/// between its evaluation and the call.
#[test]
fn test_named_by_ref_argument_is_written_through_beside_an_omitted_object_default() {
    assert_output_and_clean_heap(
        r#"<?php
final class Omitted {}
final class Box {
    public array $kept = [];
    public function fill(mixed &$p = new Omitted, $o = new Omitted) { $p = [3, 4]; return 2; }
    public static function put(&$p = new Omitted, $o = new Omitted) { $p = "put"; return 1; }
}
function fill(string $h, &$p = new Omitted, $o = new Omitted) { $p = [0, 1, 2]; return 3; }
function checked(int $n, &$p = null, $o = new Omitted) { $p = $n; return $n; }
function both(&$p, &$q = null, $o = new Omitted) { $p .= "!"; $q = $p; return $o instanceof Omitted; }
function locals(mixed $n) {
    $a = []; echo fill("a", p: $a), " ", implode(",", $a), "\n";
    $b = "old"; echo fill("a", p: $b, o: 1), " ", implode(",", $b), "\n";
    $c = "x"; echo checked($n, p: $c), " ", var_export($c, true), "\n";
    $d = "d"; $e = "e"; var_dump(both(q: $e, p: $d)); echo $d, $e, "\n";
    $f = []; echo (new Box)->fill(p: $f), " ", implode(",", $f), "\n";
    $g = []; echo Box::put(p: $g), " ", $g, "\n";
}
locals("7");
$h = []; echo fill("a", p: $h), " ", implode(",", $h), "\n";
$i = ["k" => 1]; echo fill("a", p: $i["k"]), " ", json_encode($i), "\n";
$j = new Box; echo fill("a", p: $j->kept), " ", json_encode($j->kept), "\n";
"#,
        r#"3 0,1,2
3 0,1,2
7 7
bool(true)
d!d!
2 3,4
1 put
3 0,1,2
3 {"k":[0,1,2]}
3 [0,1,2]
"#,
    );
}
