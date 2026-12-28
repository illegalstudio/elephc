//! Purpose:
//! Ownership regressions for omitted arguments whose default comes from the selected override.
//!
//! Called from:
//! - `cargo test --test codegen_tests_runtime dispatched_default_owners`.
//!
//! Key details:
//! - Array, string and object defaults are built in one arm of a runtime selection and must be
//!   released exactly once, on return, after a throwing default and through a reference.
//! - The fixtures run under heap debug and expect a clean leak summary.

use crate::support::*;

/// Runs `source` under heap debug, expecting `expected` on stdout and no leaked block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Scalar, inherited, interface and `static::` selections leave the heap balanced.
#[test]
fn test_dispatched_scalar_defaults_are_heap_clean() {
    assert_clean(
        r#"<?php
class A {
    function n(int $r = 4): int { return $r; }
    static function s(string $q = "a"): string { return $q; }
    static function go(): string { return static::s() . static::s(...[]); }
}
class B extends A {
    function n(int $r = 7): int { return $r; }
    static function s(string $q = "b" . PHP_VERSION_ID % 1): string { return $q; }
}
interface I { function m(string $s = "i"): string; }
class X implements I { function m(string $s = "x" . M_PI % 2): string { return $s; } }
function v(A $o) { return $o->n(); }
function i(I $o) { return $o->m() . $o->m(str_repeat("q", 3)); }
echo v(new A), v(new B), A::go(), B::go(), i(new X);
"#,
        "47aab0b0x1qqq",
    );
}

/// Hash, list, string and object defaults are released once per call, whichever arm ran and
/// whichever of the parameters the caller supplied.
#[test]
fn test_dispatched_container_and_object_defaults_are_released_once() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, " "; } }
class A {
    function n(array $r = [], ?string $s = null, ?T $t = null): string { return json_encode([$r, $s, $t?->n]); }
}
class B extends A {
    const K = "kk";
    function n(array $r = ["a" => 1, "b" => [self::K]], ?string $s = "bs" . self::K, ?T $t = new T("def")): string {
        return json_encode([$r, $s, $t?->n]);
    }
}
class C extends B {
    function n(array $r = [1, 2], ?string $s = "cs", ?T $t = null): string { return json_encode([$r, $s, $t?->n]); }
}
function v(A $o) { echo $o->n(), $o->n([5]), $o->n(s: "x"), $o->n(t: new T("arg")), "\n"; }
for ($i = 0; $i < 2; $i++) { v(new A); v(new B); v(new C); }
"#,
        &concat!(
            "[[],null,null][[5],null,null][[],\"x\",null]~arg [[],null,\"arg\"]\n",
            "~def [{\"a\":1,\"b\":[\"kk\"]},\"bskk\",\"def\"]~def [[5],\"bskk\",\"def\"]",
            "~def [{\"a\":1,\"b\":[\"kk\"]},\"x\",\"def\"]~arg [{\"a\":1,\"b\":[\"kk\"]},\"bskk\",\"arg\"]\n",
            "[[1,2],\"cs\",null][[5],\"cs\",null][[1,2],\"x\",null]~arg [[1,2],\"cs\",\"arg\"]\n",
        ).repeat(2),
    );
}

/// A by-reference parameter binds storage holding the selected default, and an argument the
/// caller supplies is still written through.
#[test]
fn test_dispatched_reference_defaults_bind_their_own_storage() {
    assert_clean(
        r#"<?php
class A {
    function i(int &$x = 3) { $x++; return $x; }
    function s(string &$x = "a") { $x .= "!"; return $x; }
    function a(array &$x = [1], int $k = 0) { $x[] = $k; return json_encode($x); }
    function m(mixed &$x = null) { $r = gettype($x); $x = 5; return $r; }
    function &r(array &$x = [1]) { return $x; }
}
class B extends A {
    function i(int &$x = 30) { $x++; return $x; }
    function s(string &$x = "b") { $x .= "?"; return $x; }
    function a(array &$x = [1, 2], int $k = 9) { $x[] = $k; return json_encode($x); }
    function m(mixed &$x = "q") { $r = gettype($x); $x = 5; return $r; }
    function &r(array &$x = [1, 2]) { return $x; }
}
function v(A $o) {
    $q = [7]; $z = 1;
    echo $o->i(), $o->i($z), $z, $o->s(), $o->a(), $o->a($q), json_encode($q), $o->a(k: 4), $o->m(), json_encode($o->r()), "\n";
}
for ($i = 0; $i < 2; $i++) { v(new A); v(new B); }
"#,
        &concat!(
            "422a![1,0][7,0][7,0][1,4]NULL[1]\n",
            "3122b?[1,2,9][7,9][7,9][1,2,4]string[1,2]\n",
        ).repeat(2),
    );
}

/// A selected default that throws releases the arguments and defaults evaluated before it.
#[test]
fn test_dispatched_throwing_default_releases_earlier_operands() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, " "; } }
class A { function n(T $a, string $s = "s", int $k = 1): string { return $a->n . $s . $k; } }
class B extends A { function n(T $a, string $s = "t" . PHP_VERSION_ID % 1, int $k = 1 % 0): string { return $a->n . $s . $k; } }
function v(A $o, string $n) {
    try { return $o->n(new T($n . "!")); } catch (DivisionByZeroError $e) { return get_class($e); }
}
for ($i = 0; $i < 2; $i++) { $a = v(new A, "a"); $b = v(new B, "b"); echo $a, " ", $b, "\n"; }
"#,
        "~a! ~b! a!s1 DivisionByZeroError\n~a! ~b! a!s1 DivisionByZeroError\n",
    );
}

/// A selected by-reference object default is destroyed when its call ends, and survives only
/// when the method keeps the reference.
#[test]
fn test_dispatched_reference_default_dies_with_its_call() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, " "; } }
class A { function m(mixed &$x = null) { echo "A "; } function k(int $n, mixed &$x = null) { echo "Ak", $n, " "; } }
class B extends A { function m(mixed &$x = new T("b")) { echo "B "; } function k(int $n, mixed &$x = new T("k")) { echo "Bk "; $x = $n + 10; } }
class X extends A { public $keep; function m(mixed &$x = new T("x")) { $this->keep = &$x; echo "X "; } }
function v(A $o) { $o->m(); echo "after "; $o->m(); $o->k(1); echo "after "; $q = 2; $o->k(3, $q); echo is_object($q) ? $q->n : $q, "\n"; }
v(new A); v(new B); v(new X); echo "end\n";
"#,
        "A after A Ak1 after Ak3 2\nB ~b after B ~b Bk ~k after Bk 13\nX after ~x X Ak1 after Ak3 2\n~x end\n",
    );
}

/// Branching a whole call by class releases temporary, nullable and chained receivers once.
#[test]
fn test_dispatched_widened_defaults_release_owned_receivers() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct(){ echo "~",$this->n," "; } }
interface I { function m(string $x = "a"); function r(mixed &$x = null): ?I; }
class B implements I { function __destruct(){ echo "~B "; } function m(mixed $x = 7){ return gettype($x); } function r(mixed &$x = new T("r")): ?I { return $this; } }
class C implements I { function m(string $x = "a"){ return "C".$x; } function r(mixed &$x = null): ?I { return $this; } }
class K { function __destruct(){ echo "~K "; } function m(string $x = "k"){ return $x; } } class L extends K { function m(?string $x = null, int $k = 4){ return gettype($x).$k; } }
function mk(int $i): ?I { return match($i) { 0 => new B, 1 => new C, default => null }; }
function mc(int $i): ?K { return match($i) { 0 => new K, 1 => new L, default => null }; }
class H { public ?I $i = null; public ?K $k = null; }
for ($i = 0; $i < 3; $i++) { echo mk($i)?->m() ?? "null", " ", mk($i)?->r()?->m() ?? "null", " ", mc($i)?->m() ?? "null", "\n";
 $h = new H; $h->i = mk($i); $h->k = mc($i); $q = mc($i); echo $h->i?->m() ?? "N", $h->k?->m() ?? "N", $q?->m() ?? "N", "\n"; if ($h->k) echo $h->k->m(), $q->m(), "\n"; }
echo mk(0)->m(), mc(1)->m(), "\n";
"#,
        "~B integer ~r ~B integer ~K k\nintegerkk\nkk\nCa Ca ~K NULL4\n~B ~K ~K CaNULL4NULL4\nNULL4NULL4\nnull null null\n~K ~K NNN\n~B integer~K NULL4\n",
    );
}

/// `$r =& $o->m()` binds the reference of whichever override ran.
#[test]
fn test_dispatched_defaults_transfer_reference_results() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct(){ echo "~",$this->n," "; } }
class A { protected $d = 5; function &ref(mixed &$x = null){ return $this->d; } function show(){ return $this->d; } }
class B extends A { protected $e = 6; function &ref(mixed &$x = new T("ref")){ return $this->e; } function show(){ return $this->d.$this->e; } }
class C extends B { function &ref(mixed &$x = 3){ return $this->e; } }
function go(A $o){ $r = &$o->ref(); $r++; echo $o->show(), " $r\n"; }
go(new A); go(new B); go(new C); go(new C);
"#,
        "6 6\n~ref 57 7\n57 7\n57 7\n",
    );
}

/// A temporary receiver whose destructor throws does not strand the value its call returned.
#[test]
fn test_dispatched_defaults_release_results_when_receiver_destructor_throws() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, " "; } }
class A {
    function __construct(public bool $throws = false) {}
    function __destruct() { echo "~recv "; if ($this->throws) { throw new Exception("dtor"); } }
    function obj(string $x = "a"): ?T { return new T("A" . $x); }
    function arr(string $x = "a"): array { return [new T("arrA")]; }
    function str(string $x = "a"): string { return str_repeat($x, 3); }
    function num(string $x = "a"): int { return 1; }
    function nothing(string $x = "a"): void { echo "A"; }
}
class B extends A {
    function obj(mixed $x = 7): ?T { return new T("B" . gettype($x)); }
    function arr(mixed $x = 7): array { return [new T("arrB")]; }
    function str(mixed $x = 7): string { return str_repeat(gettype($x), 2); }
    function num(mixed $x = 7): int { return $x; }
    function nothing(mixed $x = 7): void { echo "B", $x; }
}
function make(bool $b, bool $throws): A { return $b ? new B($throws) : new A($throws); }
function run(bool $b, bool $throws) {
    try { $r = make($b, $throws)->obj(); echo "got ", $r->n, " "; unset($r); } catch (Exception $e) { echo $e->getMessage(), " "; } unset($e);
    try { $r = make($b, $throws)->arr(); echo count($r), " "; unset($r); } catch (Exception $e) { echo $e->getMessage(), " "; } unset($e);
    try { echo make($b, $throws)->str(), " "; } catch (Exception $e) { echo $e->getMessage(), " "; } unset($e);
    try { echo make($b, $throws)->num(), " "; } catch (Exception $e) { echo $e->getMessage(), " "; } unset($e);
    try { make($b, $throws)->nothing(); } catch (Exception $e) { echo $e->getMessage(), " "; } unset($e);
    echo "\n";
}
for ($i = 0; $i < 2; $i++) { run(false, false); run(true, false); run(false, true); run(true, true); }
"#,
        "~recv got Aa ~Aa ~recv 1 ~arrA ~recv aaa ~recv 1 A~recv \n~recv got Binteger ~Binteger ~recv 1 ~arrB ~recv integerinteger ~recv 7 B7~recv \n~recv ~Aa dtor ~recv ~arrA dtor ~recv dtor ~recv dtor A~recv dtor \n~recv ~Binteger dtor ~recv ~arrB dtor ~recv dtor ~recv dtor B7~recv dtor \n~recv got Aa ~Aa ~recv 1 ~arrA ~recv aaa ~recv 1 A~recv \n~recv got Binteger ~Binteger ~recv 1 ~arrB ~recv integerinteger ~recv 7 B7~recv \n~recv ~Aa dtor ~recv ~arrA dtor ~recv dtor ~recv dtor A~recv dtor \n~recv ~Binteger dtor ~recv ~arrB dtor ~recv dtor ~recv dtor B7~recv dtor \n",
    );
}
