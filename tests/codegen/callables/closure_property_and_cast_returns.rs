//! Purpose:
//! Integration tests for a closure without a declared return type whose body is
//! `return $x->...;` or `return (array) $x;`. EIR re-derives that closure's return type, and both
//! shapes took a syntactic guess there: `int` for a property read through anything but a plain
//! variable or `$this`, and `array<int>` for the cast. A string property came back as `0`, and
//! `(array) $r` of a string aborted the program.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Fixtures run under `--heap-debug` and must report a clean leak summary, because the returned
//!   value crosses the closure boundary as an owned or boxed value. The `__get()` one is the
//!   exception, for the reason it documents.
//! - Expected values are real `php` output for the same fixtures.

use crate::support::*;

/// Runs `source` under heap debugging and asserts its stdout and a clean leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(
        out.stderr.contains("leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The reported shape: a property of an `array`, `mixed` or untyped parameter's element.
#[test]
fn test_closure_returning_a_property_of_an_element_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class P {
    public string $s = "one";
    public float $f = 1.5;
    public int $i = 7;
    public ?string $n = null;
    public array $a = ["k" => "v"];
    public $u = "unt";
}
class Q {
    public P $p;
    public ?P $none = null;
    public $any;
    public function __construct() { $this->p = new P(); $this->any = new P(); }
    public function get(): P { return $this->p; }
    public function own() { return fn() => $this->p->s; }
}
class R { public Q $q; public function __construct() { $this->q = new Q(); } }
$a = function (array $r) { return $r["o"]->s; };
$m = fn(mixed $r) => $r["o"]->f;
$u = fn($r) => $r["o"]->a;
$list = fn(P ...$r) => $r[1]->i;
$item = fn(array $r) => $r["o"]->a["k"];
var_dump($a(["o" => new P()]), $m(["o" => new P()]), $u(["o" => new P()]), $list(new P(), new P()), $item(["o" => new P()]));
echo strlen($a(["o" => new P()])), strtoupper($a(["o" => new P()])), $m(["o" => new P()]) + 1, "\n";
"#,
        "string(3) \"one\"\nfloat(1.5)\narray(1) {\n  [\"k\"]=>\n  string(1) \"v\"\n}\nint(7)\nstring(1) \"v\"\n3ONE2.5\n",
    );
}

/// Object, `mixed`, untyped and nullable parameters read directly.
#[test]
fn test_closure_returning_a_property_of_a_parameter_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class P {
    public string $s = "one";
    public float $f = 1.5;
    public int $i = 7;
    public ?string $n = null;
    public array $a = ["k" => "v"];
    public $u = "unt";
}
class Q {
    public P $p;
    public ?P $none = null;
    public $any;
    public function __construct() { $this->p = new P(); $this->any = new P(); }
    public function get(): P { return $this->p; }
    public function own() { return fn() => $this->p->s; }
}
class R { public Q $q; public function __construct() { $this->q = new Q(); } }
$t = fn(P $r) => $r->n;
$v = fn(P $r) => $r->u;
$m = fn(mixed $r) => $r->f;
$u = fn($r) => $r->s;
$z = fn(?P $r) => $r->s;
var_dump($t(new P()), $v(new P()), $m(new P()), $u(new P()), $z(new P()), @$z(null));
"#,
        "NULL\nstring(3) \"unt\"\nfloat(1.5)\nstring(3) \"one\"\nstring(3) \"one\"\nNULL\n",
    );
}

/// `$a->b->c` through typed, untyped, nullable and `$this` links, for each kind of receiver.
#[test]
fn test_closure_returning_a_chained_property_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class P {
    public string $s = "one";
    public float $f = 1.5;
    public int $i = 7;
    public ?string $n = null;
    public array $a = ["k" => "v"];
    public $u = "unt";
}
class Q {
    public P $p;
    public ?P $none = null;
    public $any;
    public function __construct() { $this->p = new P(); $this->any = new P(); }
    public function get(): P { return $this->p; }
    public function own() { return fn() => $this->p->s; }
}
class R { public Q $q; public function __construct() { $this->q = new Q(); } }
$t = fn(Q $r) => $r->p->s;
$f = fn(Q $r) => $r->p->f;
$i = fn(Q $r) => $r->p->i;
$any = fn(Q $r) => $r->any->s;
$none = fn(Q $r) => @$r->none->s;
$deep = fn(R $r) => $r->q->p->a;
$untyped = fn($r) => $r->q->p->s;
$mixed = fn(mixed $r) => $r->q->any->f;
$object = fn(R $r) => $r->q->p;
var_dump($t(new Q()), $f(new Q()), $i(new Q()), $any(new Q()), $none(new Q()), $deep(new R()));
var_dump($untyped(new R()), $mixed(new R()), $object(new R())->s, (new Q())->own()());
"#,
        "string(3) \"one\"\nfloat(1.5)\nint(7)\nstring(3) \"one\"\nNULL\narray(1) {\n  [\"k\"]=>\n  string(1) \"v\"\n}\nstring(3) \"one\"\nfloat(1.5)\nstring(3) \"one\"\nstring(3) \"one\"\n",
    );
}

/// Captured objects and containers, by value, through `use`, and by reference.
#[test]
fn test_closure_returning_a_property_of_a_captured_receiver_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class P {
    public string $s = "one";
    public float $f = 1.5;
    public int $i = 7;
    public ?string $n = null;
    public array $a = ["k" => "v"];
    public $u = "unt";
}
class Q {
    public P $p;
    public ?P $none = null;
    public $any;
    public function __construct() { $this->p = new P(); $this->any = new P(); }
    public function get(): P { return $this->p; }
    public function own() { return fn() => $this->p->s; }
}
class R { public Q $q; public function __construct() { $this->q = new Q(); } }
$q = new Q(); $r = new R(); $list = [new P(), new P()]; $map = ["o" => new P(), "x" => 1];
$s = fn() => $q->p->s;
$i = fn(int $k) => $list[$k]->i;
$u = function () use ($r) { return $r->q->p->a; };
$b = function () use (&$map) { return $map["o"]->s; };
$map["o"]->s = "late" . $argc;
$quiet = fn() => (@$q->p)->f;
var_dump($s(), $i(1) + 1, @$i(9), $u(), $b(), $quiet());
$w = function &() use ($r) { return $r->q->p->a; };
$ref = &$w();
$ref["n"] = 1;
echo json_encode($r->q->p->a), implode(",", array_map(fn($p) => $p->s, $list)), "\n";
"#,
        "string(3) \"one\"\nint(8)\nNULL\narray(1) {\n  [\"k\"]=>\n  string(1) \"v\"\n}\nstring(5) \"late1\"\nfloat(1.5)\n{\"k\":\"v\",\"n\":1}one,one\n",
    );
}

/// A receiver without a recorded type (`new`, `clone`, a merge, a call) and an undeclared
/// property are read as a boxed value.
#[test]
fn test_closure_returning_a_property_of_a_computed_receiver_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class P {
    public string $s = "one";
    public float $f = 1.5;
    public int $i = 7;
    public ?string $n = null;
    public array $a = ["k" => "v"];
    public $u = "unt";
}
class Q {
    public P $p;
    public ?P $none = null;
    public $any;
    public function __construct() { $this->p = new P(); $this->any = new P(); }
    public function get(): P { return $this->p; }
    public function own() { return fn() => $this->p->s; }
}
class R { public Q $q; public function __construct() { $this->q = new Q(); } }
class Par { private $x = "priv"; public function r() { return fn() => $this->x; } }
class Chi extends Par { public int $x = 3; }
$q = new Q(); $o = new stdClass; $o->z = "std"; $o->c = $q;
$new = fn() => (new P())->s;
$clone = fn() => (clone $q->p)->f;
$pick = fn(bool $z) => ($z ? $q->p : new P())->s;
$call = fn() => $q->get()->s;
$std = fn(stdClass $r) => $r->z;
$chain = fn() => $o->c->p->s;
$child = fn(Chi $c) => $c->x;
$dflt = fn(array $r) => $r["o"]->s ?? "dflt";
var_dump($new(), $clone(), $pick(true), $pick(false), $call(), $std($o), $chain());
var_dump($child(new Chi()), (new Chi())->r()(), $dflt(["o" => new P()]), $dflt([]));
"#,
        "string(3) \"one\"\nfloat(1.5)\nstring(3) \"one\"\nstring(3) \"one\"\nstring(3) \"one\"\nstring(3) \"std\"\nstring(3) \"one\"\nint(3)\nstring(4) \"priv\"\nstring(3) \"one\"\nstring(4) \"dflt\"\n",
    );
}

/// A `resource` slot keeps its tag instead of turning into its integer id.
#[test]
fn test_closure_returning_a_resource_property_keeps_its_tag() {
    assert_clean_output(
        r#"<?php
class F { public $h; public function __construct() { $this->h = fopen("php://memory", "r"); } }
class G { public F $f; public function __construct() { $this->f = new F(); } }
$g = new G();
$read = fn() => $g->f->h;
$cast = fn(G $x) => (array) $x->f->h;
var_dump(is_resource($read()), is_resource($cast($g)[0]));
"#,
        "bool(true)\nbool(true)\n",
    );
}

/// The reported cast: `(array)` of an untyped or `mixed` parameter, whatever it holds.
///
/// Each untyped closure is called with one type, because the checker pins the parameter to it.
#[test]
fn test_closure_returning_an_array_cast_of_an_untyped_value_keeps_its_elements() {
    assert_clean_output(
        r#"<?php
class P { public string $s = "one"; public int $i = 7; }
$s = fn($r) => (array) $r;
$a = fn($r) => (array) $r;
$n = fn($r) => (array) $r;
$f = fn($r) => (array) $r;
$m = fn(mixed $r) => (array) $r;
var_dump($s("casted"), $a(["a" => 1]), $n(null), $f(1.5));
var_dump($m("m"), $m(["q" => "z"]), $m([]), $m(4), $m(true), $m(new P()));
echo strlen($s("casted")[0]), count($m("x")), "\n";
foreach ($s("it") as $k => $v) { echo $k, $v, "\n"; }
$copy = $s("w"); $copy[] = "q";
echo json_encode($copy), "\n";
"#,
        "array(1) {\n  [0]=>\n  string(6) \"casted\"\n}\narray(1) {\n  [\"a\"]=>\n  int(1)\n}\narray(0) {\n}\narray(1) {\n  [0]=>\n  float(1.5)\n}\narray(1) {\n  [0]=>\n  string(1) \"m\"\n}\narray(1) {\n  [\"q\"]=>\n  string(1) \"z\"\n}\narray(0) {\n}\narray(1) {\n  [0]=>\n  int(4)\n}\narray(1) {\n  [0]=>\n  bool(true)\n}\narray(2) {\n  [\"s\"]=>\n  string(3) \"one\"\n  [\"i\"]=>\n  int(7)\n}\n61\n0it\n[\"w\",\"q\"]\n",
    );
}

/// Casts of declared scalar, array, object, nullable and union parameters.
#[test]
fn test_closure_returning_an_array_cast_of_a_typed_value_keeps_its_elements() {
    assert_clean_output(
        r#"<?php
class P { public string $s = "one"; public int $i = 7; }
$s = fn(string $r) => (array) $r;
$a = fn(array $r) => (array) $r;
$f = fn(float $r) => (array) $r;
$i = fn(int $r) => (array) $r;
$b = fn(bool $r) => (array) $r;
$n = fn(?string $r) => (array) $r;
$u = fn(int|string $r) => (array) $r;
$o = fn(P $r) => (array) $r;
var_dump($s("s"), $a(["k" => 1.5]), $a(["l"]), $f(2.5), $i(2), $b(false), $n("ns"), $n(null), $u("u"), $u(4), $o(new P()));
"#,
        "array(1) {\n  [0]=>\n  string(1) \"s\"\n}\narray(1) {\n  [\"k\"]=>\n  float(1.5)\n}\narray(1) {\n  [0]=>\n  string(1) \"l\"\n}\narray(1) {\n  [0]=>\n  float(2.5)\n}\narray(1) {\n  [0]=>\n  int(2)\n}\narray(1) {\n  [0]=>\n  bool(false)\n}\narray(1) {\n  [0]=>\n  string(2) \"ns\"\n}\narray(0) {\n}\narray(1) {\n  [0]=>\n  string(1) \"u\"\n}\narray(1) {\n  [0]=>\n  int(4)\n}\narray(2) {\n  [\"s\"]=>\n  string(3) \"one\"\n  [\"i\"]=>\n  int(7)\n}\n",
    );
}

/// Captured strings, arrays and members, by value and by reference.
#[test]
fn test_closure_returning_an_array_cast_of_a_captured_value_keeps_its_elements() {
    assert_clean_output(
        r#"<?php
class P { public string $s = "one"; public array $l = ["x"]; public $m = "mm"; }
$str = "cap" . $argc; $arr = ["x", "y" . $argc]; $map = ["a" => "A", "b" => 2]; $obj = new P();
$list = fn() => (array) $arr;
$hash = function () use ($map) { return (array) $map; };
$late = function () use (&$str) { return (array) $str; };
$val = fn() => (array) $str;
$ps = fn() => (array) $obj->s;
$pl = fn() => (array) $obj->l;
$pm = fn() => (array) $obj->m;
$el = fn(array $r) => (array) $r["k"];
$str = "late" . $argc;
$copy = $list(); $copy[] = "n";
var_dump($copy, count($arr), $hash(), $late(), $val(), $ps(), $pl(), $pm(), $el(["k" => "e"]), $el(["k" => ["e"]]));
"#,
        "array(3) {\n  [0]=>\n  string(1) \"x\"\n  [1]=>\n  string(2) \"y1\"\n  [2]=>\n  string(1) \"n\"\n}\nint(2)\narray(2) {\n  [\"a\"]=>\n  string(1) \"A\"\n  [\"b\"]=>\n  int(2)\n}\narray(1) {\n  [0]=>\n  string(5) \"late1\"\n}\narray(1) {\n  [0]=>\n  string(4) \"cap1\"\n}\narray(1) {\n  [0]=>\n  string(3) \"one\"\n}\narray(1) {\n  [0]=>\n  string(1) \"x\"\n}\narray(1) {\n  [0]=>\n  string(2) \"mm\"\n}\narray(1) {\n  [0]=>\n  string(1) \"e\"\n}\narray(1) {\n  [0]=>\n  string(1) \"e\"\n}\n",
    );
}

/// Casts of literals, operators, calls and other casts, and casts inside merges, literals and
/// callbacks.
#[test]
fn test_closure_returning_an_array_cast_of_a_computed_value_keeps_its_elements() {
    assert_clean_output(
        r#"<?php
$ss = fn($r) => (array) (string) $r;
$aa = fn($r) => (array) (array) $r;
$cat = fn($a, $b) => (array) ($a . $b);
$add = fn(mixed $a, mixed $b) => (array) ($a + $b);
$co = fn(mixed $a) => (array) ($a ?? "dd");
$lit = fn() => (array) "lit";
$nul = fn() => (array) null;
$arr = fn() => (array) [1, "z"];
$fun = fn() => (array) strtoupper("up");
$quiet = fn($r) => @(array) $r;
echo json_encode([$ss(12), $aa("aa"), $cat("x", "y"), $add(1, 2.5), $add(["a" => "s"], ["b" => 1])]), "\n";
echo json_encode([$co(null), $co("g"), $lit(), $nul(), $arr(), $fun(), $quiet("sup")]), "\n";
$tern = fn(mixed $r) => is_string($r) ? (array) $r : $r;
$in = fn($r) => [(array) $r, 1];
$key = fn($r) => ["k" => (array) $r];
echo json_encode([$tern("t"), $tern(5), $in("nest"), $key("nest")]), "\n";
echo json_encode(array_map(fn(mixed $r) => (array) $r, ["a", ["b"]])), "\n";
"#,
        "[[\"12\"],[\"aa\"],[\"xy\"],[3.5],{\"a\":\"s\",\"b\":1}]\n[[\"dd\"],[\"g\"],[\"lit\"],[],[1,\"z\"],[\"UP\"],[\"sup\"]]\n[[\"t\"],5,[[\"nest\"],1],{\"k\":[\"nest\"]}]\n[[\"a\"],[\"b\"]]\n",
    );
}

/// A property answered by `__get()` returns what the accessor returns.
///
/// Only stdout is asserted: reading `$m->foo` leaks the boxed name outside closures too.
#[test]
fn test_closure_returning_a_magic_property_keeps_its_type() {
    let out = compile_and_run(
        r#"<?php
class M { public function __get($n) { return "magic-" . $n; } }
$g = fn(M $r) => $r->foo;
var_dump($g(new M()));
"#,
    );
    assert_eq!(out, "string(9) \"magic-foo\"\n");
}

/// A closure reading through `$this` keeps the value's type after being rebound to an unrelated
/// class whose members hold other types, and a by-reference one still aliases the property.
#[test]
fn test_closure_returning_a_member_of_a_rebound_this_keeps_its_type() {
    assert_clean_output(
        r#"<?php
class Inner { public $s = "inner"; }
class Other { public $s = 8; }
class B {
    public $p = ["bs"]; public string $n = "bn"; public float $x = 2.5; public $a = "arr"; public $o;
    public function __construct() { $this->o = new Inner(); }
    public function m() { return "bm"; }
}
class C {
    public $p = [1, 2]; public int $n = 4; public int $x = 1; public int $a = 3; public Other $o;
    public function __construct() { $this->o = new Other(); }
    public function m() { return 5; }
    public function element() { return function () { return $this->p[0]; }; }
    public function property() { return fn() => $this->n; }
    public function number() { return fn() => $this->x; }
    public function chain() { return fn() => $this->o->s; }
    public function method() { return fn() => $this->m(); }
    public function cast() { return fn() => (array) $this->a; }
    public function grow() { $w = function &() { return $this->p; }; $ref = &$w(); $ref[] = 3; }
}
$c = new C(); $b = new B();
var_dump($c->element()(), $c->property()(), $c->number()(), $c->chain()(), $c->method()(), $c->cast()());
var_dump(Closure::bind($c->element(), $b, B::class)(), Closure::bind($c->property(), $b, B::class)());
var_dump(Closure::bind($c->number(), $b, B::class)(), Closure::bind($c->chain(), $b, B::class)());
var_dump(Closure::bind($c->method(), $b, B::class)(), Closure::bind($c->cast(), $b, B::class)());
$c->grow();
echo json_encode($c->p), "\n";
"#,
        "int(1)\nint(4)\nint(1)\nint(8)\nint(5)\narray(1) {\n  [0]=>\n  int(3)\n}\nstring(2) \"bs\"\nstring(2) \"bn\"\nfloat(2.5)\nstring(5) \"inner\"\nstring(2) \"bm\"\narray(1) {\n  [0]=>\n  string(3) \"arr\"\n}\n[1,2,3]\n",
    );
}
