//! Purpose:
//! Regressions for by-reference arguments: a `global` variable passed from a function is the
//! global itself, and `var_dump()` marks a property only while its reference is shared.
//!
//! Called from:
//! - `cargo test --test codegen_tests_runtime` through the runtime GC module.
//!
//! Key details:
//! - Each callee reads the global directly during the call, so a copy would answer stale.
//! - Expected output was checked against PHP 8.3, with a clean heap.

use crate::support::*;

/// Runs `source` with heap debugging and asserts its output and a balanced heap.
fn assert_live(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `global` variable passed from a function keeps the callee's writes and shows them at once.
#[test]
fn test_by_ref_global_argument_from_function_keeps_writes() {
    assert_live(r#"<?php
function push(array &$a) { global $g; $a[] = 2; echo count($g), ";"; }
function replace(array &$a) { global $g; $a = [9, 9]; echo implode(",", $g), ";"; }
class M {
    static function s(array &$a) { $a[] = 3; }
    public function m(array &$a) { $a[] = 4; }
    static function run() { global $g; self::s($g); (new M)->m($g); echo count($g), ";"; }
}
function run() { global $g; push($g); push($g); M::run(); replace($g); echo implode(",", $g); }
$g = [1];
run();
"#, "2;3;5;9,9;9,9");
}

/// A `global` holding an object is bound to a class-typed parameter, so a replacement is kept
/// and visible at once, and a global of another type is still refused.
#[test]
fn test_by_ref_global_object_argument_is_the_global_itself() {
    assert_live(r#"<?php
class Foo { public function __construct(public int $n = 1) {} }
function swap(Foo &$x) { $x->n = 7; $x = new Foo($x->n + 1); global $o; echo $o->n, ";"; }
function run() { global $o; $o = new Foo(); swap($o); echo $o->n, ";"; }
for ($i = 0; $i < 3; $i++) { run(); }
function typed(Foo &$x) { echo "in"; }
function refuse() { global $z; $z = 5; try { typed($z); } catch (TypeError $e) { echo "TypeError"; } }
refuse();
"#, "8;8;8;8;8;8;TypeError");
}

/// A property that was bound to a parameter and has no other alias dumps without `&`.
#[test]
fn test_var_dump_omits_reference_marker_after_by_ref_call() {
    assert_live(r#"<?php
class O { public array $items = [1]; public int $n = 1; }
function push(array &$a) { $a[] = 2; }
function num(int &$a) { $a = 3; }
$o = new O;
push($o->items);
num($o->n);
var_dump($o->items);
ob_start();
var_dump($o);
echo str_contains(ob_get_clean(), "&") ? "marked" : "plain", "\n";
$r = &$o->n;
ob_start();
var_dump($o);
echo str_contains(ob_get_clean(), "&int(3)") ? "marked" : "plain", "\n";
"#, "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nplain\nmarked\n");
}

/// A property or static property passed by reference is read live inside the callee.
#[test]
fn test_by_ref_property_argument_is_read_live_during_the_call() {
    assert_live(
        r#"<?php
class P {
    public array $items = [];
    public int $n = 1;
    public string $s = "a";
    public static array $list = [];
}
function add(array &$a, P $p) { $a[] = 'x'; echo count($p->items), ";"; $a = ['y']; echo $p->items[0], ";"; }
function bump(int &$n, P $p) { $n++; echo $p->n, ";"; }
function str(string &$s, P $p) { $s .= "b"; echo $p->s, ";"; }
function push(array &$a) { $a[] = 1; echo count(P::$list), ";"; }
$p = new P;
add($p->items, $p);
bump($p->n, $p);
str($p->s, $p);
push(P::$list);
"#,
        "1;y;2;ab;1;",
    );
}

/// A live write of a value the declared property refuses throws and keeps the property,
/// for instance properties, their clones and static properties.
#[test]
fn test_live_property_reference_keeps_the_declared_type() {
    // Unwinding out of the callee leaks its boxed argument, with or without a live binding,
    // so this case asserts output only.
    let out = compile_and_run(
        r#"<?php
class P { public int $n = 1; public static int $k = 0; }
function put(int &$x, mixed $v) { $x = $v; }
$p = new P;
$c = clone $p;
try { put($c->n, "zz"); } catch (TypeError $e) { echo $e->getMessage(), ";"; }
try { put(P::$k, "zz"); } catch (TypeError $e) { echo $e->getMessage(), ";"; }
put($p->n, "7");
echo $c->n, ";", P::$k, ";", $p->n;
"#,
    );
    assert_eq!(
        out,
        "Cannot assign string to reference held by property P::$n of type int;\
Cannot assign string to reference held by property P::$k of type int;1;0;7",
    );
}

/// Nullable properties are read live, and a live write still checks the declared class.
#[test]
fn test_nullable_property_argument_is_read_live_and_checked() {
    // Unwinding out of the callee leaks its boxed argument, so this case asserts output only.
    let out = compile_and_run(
        r#"<?php
class A {}
class P { public ?A $a = null; public ?int $n = 2; public ?array $l = null; public A $o; }
function fa(?A &$x, P $p) { $x = new A; echo get_class($p->a), ";"; }
function fn1(?int &$x, P $p) { $x = 9; echo $p->n, ";"; }
function fl(?array &$x, P $p) { $x = [1]; echo count($p->l), ";"; }
function put(?A &$x, mixed $v) { $x = $v; }
function obj(A &$x, mixed $v) { $x = $v; }
$p = new P;
$p->o = new A;
fa($p->a, $p);
fn1($p->n, $p);
fl($p->l, $p);
try { put($p->a, "zz"); } catch (TypeError $e) { echo $e->getMessage(), ";"; }
try { obj($p->o, 5); } catch (TypeError $e) { echo $e->getMessage(), ";"; }
"#,
    );
    assert_eq!(
        out,
        "A;9;1;Cannot assign string to reference held by property P::$a of type ?A;\
Cannot assign int to reference held by property P::$o of type A;",
    );
}

/// A union property is read live, and every write through it, from a statically typed value,
/// a `mixed` one or an escaped alias, is converted or refused as PHP does.
#[test]
fn test_live_union_property_reference_converts_like_php() {
    assert_live(r#"<?php
class Foo {} class Bar {}
function m(mixed $v) { return $v; }
class H {
    public int|string $v = 1;
    public Foo|Bar $o;
    public int|float $g = 1;
    public static int|string $s = 1;
}
function text(int|string &$x, H $h) { $x = "z"; echo $h->v, ";"; $x = m(2.0); echo gettype($h->v), ";"; }
function escape(int|string &$x, H $h) {
    try { widen($x); } catch (TypeError $e) { echo $e->getMessage(), ";"; }
    echo $h->v, ";";
}
function widen(mixed &$m) { $m = [1]; }
function shared(int|string &$x, mixed $s) { $x = $s; echo gettype(H::$s), ";"; }
function swap(Foo|Bar &$x, H $h) { $x = new Bar(); echo get_class($h->o), ";"; }
function number(int|float &$x, mixed $s, H $h) {
    try { $x = $s; } catch (TypeError $e) { echo "TypeError;"; }
    echo gettype($h->g), ";";
}
for ($i = 0; $i < 2; $i++) {
    $h = new H(); $h->o = new Foo();
    text($h->v, $h);
    escape($h->v, $h);
    shared(H::$s, 1.0); shared(H::$s, "q");
    swap($h->o, $h); echo get_class($h->o), ";";
    number($h->g, "1.5", $h); number($h->g, "x", $h);
    $c = clone $h; text($c->v, $c); echo $h->v, "|";
}
"#, &"z;integer;Cannot assign array to reference held by property H::$v of type string|int;2;\
integer;string;Bar;Bar;double;TypeError;double;z;integer;2|".repeat(2));
}

/// A non-nullable object property, instance or static, is bound to its class's by-reference
/// parameter, and still works on the calls that copy it.
#[test]
fn test_live_object_property_argument_is_replaced_in_place() {
    assert_live(r#"<?php
class A { public function __construct(public int $n = 1) {} }
class H {
    public A $a;
    public static A $s;
    public function __construct() { $this->a = new A(); }
}
function lv(A &$x, H $h) { $x = new A($x->n + 1); echo $h->a->n, ";"; $h->a = new A(50); echo $x->n, ";"; }
function st(A &$x) { $x = new A($x->n + 1); echo H::$s->n, ";"; }
function mx(mixed &$m) { $m = new A($m->n + 10); }
function nu(?A &$m) { $m = new A($m->n + 100); }
for ($i = 0; $i < 2; $i++) {
    $h = new H(); H::$s = new A();
    lv($h->a, $h); mx($h->a); nu($h->a); echo $h->a->n, ";", get_class($h->a), ";";
    st(H::$s); mx(H::$s); nu(H::$s); echo H::$s->n, "|";
}
"#, &"2;50;160;A;2;112|".repeat(2));
}

/// `static::$property` passed by reference still compiles when dynamic `eval()` is present.
#[test]
fn test_late_static_property_argument_compiles_beside_eval() {
    let out = compile_and_run(
        r#"<?php
class C {
    public static int $n = 1;
    public static function run(): void { bump(static::$n); echo static::$n; }
}
function bump(int &$n) { $n++; }
C::run();
$code = $argc > 0 ? 'echo ";ok";' : '';
eval($code);
"#,
    );
    assert_eq!(out, "2;ok");
}

/// A value of another type written through a by-reference scalar property is converted as PHP
/// converts it, or refused with PHP's `TypeError`, for plain and nullable declarations.
#[test]
fn test_live_property_reference_converts_written_values() {
    assert_live(
        r#"<?php
class O {}
class C {
    public ?float $f = 0.5; public ?string $s = "a"; public ?int $i = 0; public ?bool $b = false;
    public float $pf = 0.5; public string $ps = "a"; public int $pi = 0;
    public static ?int $si = 1; public static string $ss = "";
}
function f(?float &$x, mixed $v) { $x = $v; }
function s(?string &$x, mixed $v) { $x = $v; }
function i(?int &$x, mixed $v) { $x = $v; }
function b(?bool &$x, mixed $v) { $x = $v; }
function pf(float &$x, mixed $v) { $x = $v; }
function ps(string &$x, mixed $v) { $x = $v; }
function pi_(int &$x, mixed $v) { $x = $v; }
foreach ($argc > 0 ? [2, "5", 1.0, true, null] : [] as $v) {
    $c = new C();
    f($c->f, $v); s($c->s, $v); i($c->i, $v); b($c->b, $v); i(C::$si, $v);
    echo json_encode([$c->f === null ? null : is_float($c->f), $c->s, $c->i, $c->b, C::$si]), "\n";
    if ($v !== null) {
        pf($c->pf, $v); ps($c->ps, $v); pi_($c->pi, $v); ps(C::$ss, $v);
        echo json_encode([is_float($c->pf), $c->ps, $c->pi, C::$ss]), "\n";
    }
}
foreach ($argc > 0 ? ["abc", new O()] : [] as $v) {
    $c = new C();
    try { i($c->i, $v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { ps($c->ps, $v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    echo $c->i, $c->ps, "\n";
}
"#,
        concat!(
            "[true,\"2\",2,true,2]\n[true,\"2\",2,\"2\"]\n",
            "[true,\"5\",5,true,5]\n[true,\"5\",5,\"5\"]\n",
            "[true,\"1\",1,true,1]\n[true,\"1\",1,\"1\"]\n",
            "[true,\"1\",1,true,1]\n[true,\"1\",1,\"1\"]\n",
            "[null,null,null,null,null]\n",
            "Cannot assign string to reference held by property C::$i of type ?int\n0abc\n",
            "Cannot assign O to reference held by property C::$i of type ?int\n",
            "Cannot assign O to reference held by property C::$ps of type string\n0a\n",
        ),
    );
}

/// Under `strict_types`, a write through a by-reference property accepts only the declared types
/// and `int` for `float`, throwing PHP's `TypeError` for everything else.
#[test]
fn test_live_property_reference_honors_strict_types() {
    assert_live(
        r#"<?php
declare(strict_types=1);
class C { public ?float $f = 0.5; public int $i = 0; public int|string $u = 0; }
function f(?float &$x, mixed $v) { $x = $v; }
function i(int &$x, mixed $v) { $x = $v; }
function u(int|string &$x, mixed $v) { $x = $v; }
foreach ($argc > 0 ? [2, "5", true] : [] as $v) {
    $c = new C();
    try { f($c->f, $v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { i($c->i, $v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { u($c->u, $v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump($c->f, $c->i, $c->u);
}
"#,
        concat!(
            "float(2)\nint(2)\nint(2)\n",
            "Cannot assign string to reference held by property C::$f of type ?float\n",
            "Cannot assign string to reference held by property C::$i of type int\n",
            "float(0.5)\nint(0)\nstring(1) \"5\"\n",
            "Cannot assign true to reference held by property C::$f of type ?float\n",
            "Cannot assign true to reference held by property C::$i of type int\n",
            "Cannot assign true to reference held by property C::$u of type string|int\n",
            "float(0.5)\nint(0)\nint(0)\n",
        ),
    );
}

/// A write refused through an array element that shares a typed property's reference leaves a
/// copied or growing array intact.
#[test]
fn test_refused_element_write_keeps_the_copied_array() {
    assert_live(
        r#"<?php
class P { public int $n = 1; }
function tm(mixed &$v) {}
function f(int $i) {
    $p = new P; tm($p->n); $z = &$p->n;
    $a = ["k" => 0, "x" => str_repeat("y", 5)]; $a["k"] = &$z;
    $b = $a;
    try { $b["k"] = "zz"; } catch (TypeError $e) { echo "T "; }
    $b["x"] = "changed$i"; $b["k"] = "7";
    echo $p->n, " ", $a["k"], " ", $a["x"], " ", $b["x"], "\n";
}
for ($i = 0; $i < 3; $i++) f($i);
"#,
        "T 7 7 yyyyy changed0\nT 7 7 yyyyy changed1\nT 7 7 yyyyy changed2\n",
    );
}

/// An element write into a typed property's reference honors `strict_types` and reports the
/// line of the write.
#[test]
fn test_strict_element_write_into_property_reference_is_refused() {
    assert_live(
        r#"<?php
declare(strict_types=1);
class P { public int $n = 1; }
function tm(mixed &$v) {}
$p = new P; tm($p->n); $z = &$p->n; $a = ["k" => 0]; $a["k"] = &$z;
try { $a["k"] = "8"; } catch (TypeError $e) { echo $e->getMessage(), " ", $e->getLine(), "\n"; }
var_dump($p->n);
"#,
        "Cannot assign string to reference held by property P::$n of type int 6\nint(1)\n",
    );
}

/// The `TypeError` of a refused write through a by-reference parameter reports the line of the
/// write.
#[test]
fn test_refused_property_reference_write_reports_its_line() {
    assert_live(
        r#"<?php
class P { public int $n = 1; public ?array $a = null; }
function put(mixed &$v) {
    $v = "zz";
}
function arr(mixed &$v) {
    $v = 5;
}
$p = new P;
try { put($p->n); } catch (TypeError $e) { echo $e->getLine(), "\n"; }
try { arr($p->a); } catch (TypeError $e) { echo $e->getLine(), "\n"; }
"#,
        "4\n7\n",
    );
}

/// A global passed to `mixed &` keeps the callee's writes however the function is named: at
/// file scope, inside a function, through a callable string and through first-class syntax.
#[test]
fn test_global_passed_by_reference_keeps_writes_through_callables() {
    assert_live(
        r#"<?php
$x = $argc > 5 ? 1 : "a";
function add(mixed &$v) { $v = $v . "!"; }
function show() { global $x; echo $x, ";"; }
function inside() {
    global $x;
    $h = "add"; $h($x); show();
    $f = add(...); $f($x); show();
    add(v: $x); show();
}
add($x); show();
$h = "add"; $h($x); show();
add(v: $x); show();
inside();
echo $x;
"#,
        "a!;a!!;a!!!;a!!!!;a!!!!!;a!!!!!!;a!!!!!!",
    );
}

/// Arguments before a by-reference global run before the global is bound.
#[test]
fn test_by_ref_global_is_bound_after_earlier_arguments() {
    assert_live(
        r#"<?php
$g = $argc > 0 ? "old" : 0;
function reset_g() { unset($GLOBALS['g']); $GLOBALS['g'] = "new"; return 1; }
function f($x, mixed &$v) { echo $v, ";"; $v .= "!"; }
f(reset_g(), $g);
echo $g;
"#,
        "new;new!",
    );
}

/// An element bound to a local that aliases a typed property shares the property's reference.
#[test]
fn test_element_reference_to_a_property_alias_keeps_the_property_bound() {
    assert_live(
        r#"<?php
class P { public int $n = 1; public ?string $s = null; }
function run() {
    $p = new P; $z = &$p->n; $s = &$p->s;
    $a = ["x" => 0]; $a["k"] = &$z; $a["s"] = &$s;
    $a["k"] = "5"; $a["s"] = 7; var_dump($p->n, $z, $p->s);
    try { $a["k"] = "nope"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $p->n++; echo $a["k"], $z;
}
run();
"#,
        concat!(
            "int(5)\nint(5)\nstring(1) \"7\"\n",
            "Cannot assign string to reference held by property P::$n of type int\n66",
        ),
    );
}

/// A refused element write on an array passed by reference earlier leaves the array in place.
#[test]
fn test_refused_element_write_keeps_a_by_ref_array_local() {
    assert_live(
        r#"<?php
class P { public int $n = 1; }
function tm(mixed &$v) {}
function put(array &$a, int $k) { $a["n$k"] = $k; }
function run(int $argc) {
    $p = new P; tm($p->n); $z = &$p->n;
    $a = ["k" => 0, "x" => "y"]; $a["k"] = &$z;
    $bad = $argc > 0 ? "no" : 1;
    for ($i = 0; $i < 3; $i++) {
        $c = $a;
        try { $c["k"] = $bad; } catch (TypeError $e) { echo "T"; }
        try { $a["k"] = $bad; } catch (TypeError $e) { echo "U"; }
        put($c, $i); put($a, $i);
        echo count($c), ",", count($a), " ";
    }
}
run($argc);
"#,
        "TU3,3 TU4,4 TU5,5 ",
    );
}

/// A typed property keeps its reference when an element binds it through a by-reference
/// parameter, through an object held in an array, or before the alias appears in the source.
#[test]
fn test_element_reference_keeps_the_property_bound_however_it_was_reached() {
    assert_live(
        r#"<?php
class P { public int $n = 1; }
function g(int &$v) { $a = []; $a["k"] = &$v; $a["k"] = "5"; }
function param() { $p = new P; $z = &$p->n; g($z); var_dump($p->n); }
function held() { $r = [new P]; $y = &$r[0]->n; $y = 3; $a = []; $a["j"] = &$y; $a["j"] = "6"; var_dump($r[0]->n, $y); }
function later() {
    $p = new P;
    for ($i = 0; $i < 3; $i++) {
        if ($i > 0) { $a = []; $a["k"] = &$z; $a["k"] = "9"; var_dump($p->n); }
        $z = &$p->n;
    }
}
param(); held(); later();
"#,
        "int(5)\nint(6)\nint(6)\nint(9)\nint(9)\n",
    );
}

/// A property passed to a callable chosen at run time keeps what a by-reference target wrote,
/// and stays unchanged for a by-value target.
#[test]
fn test_property_passed_to_a_runtime_callable_keeps_by_ref_writes() {
    assert_live(
        r#"<?php
class P {
    public int $n = 1; public string $s = "s"; public $m = "m"; public ?array $a = null;
    private string $hid = "h";
    function run($h) { $h($this->hid); echo $this->hid, ";"; }
}
function app(mixed &$v) { $v = $v . "!"; }
function inc(mixed &$v) { $v = $v + 1; }
function push(mixed &$v) { $v[] = "x"; }
function val($v) { return "ret:" . (is_array($v) ? count($v) : $v); }
$names = $argc > 5 ? ["val", "val", "val"] : ["app", "inc", "push"];
[$f, $g, $k] = $names;
$p = new P;
for ($i = 0; $i < 3; $i++) { $f($p->s); $f($p->m); $g($p->n); $k($p->a); $f(v: $p->s); }
echo $p->s, ";", $p->m, ";", $p->n, ";", count($p->a), ";";
$r = $argc > 5 ? "app" : "val";
echo $r($p->s), ";", $r($p->a), ";", $p->s, ";";
$p->run($f);
"#,
        "s!!!!!!;m!!!;4;3;ret:s!!!!!!;ret:3;s!!!!!!;h!;",
    );
}

/// A runtime callable writes a by-reference property directly: in place, across a type change,
/// before it throws, and without tying a later `clone` to the original.
#[test]
fn test_runtime_callable_writes_a_property_directly() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $i = 1; public string $s = "x"; public array $a = [1]; public $u = 4; public ?string $n = null; }
function add(int &$x) { $x += 10; }
function push(array &$x) { $x[] = 1; }
function dot(&$x) { $x .= "b"; }
function retype(&$x) { $x = "str"; }
function fill(?string &$x) { $x = "set"; }
function fail(&$x) { $x[] = 2; throw new Exception("no"); }
function word(&$x) { $x = "abc"; }
function run(string $suffix) {
    $box = new Box;
    $h = 'add' . $suffix; for ($k = 0; $k < 30; $k++) { $h($box->i); }
    $copy = clone $box; $h($box->i); echo $copy->i, " ", $box->i, "\n";
    $h = 'push' . $suffix; $h($box->a); echo count($box->a), "\n";
    $h = 'dot' . $suffix; $h($box->s); echo $box->s, "\n";
    $h = 'retype' . $suffix; $h($box->u); echo $box->u, "\n";
    $h = 'fill' . $suffix; $h($box->n); echo $box->n, "\n";
    $h = 'fail' . $suffix; try { $h($box->a); } catch (Exception $e) { echo $e->getMessage(), "\n"; } echo count($box->a), "\n";
    $h = 'word' . $suffix; try { $h($box->i); } catch (TypeError $e) { echo "TypeError\n"; } echo $box->i, "\n";
}
run($argc > 5 ? 'x' : '');
"#,
    );
    assert_eq!(out, "301 311\n2\nxb\nstr\nset\nno\n3\nTypeError\n311\n");
}

/// A runtime callable takes any property the way its parameter says: dynamic and `stdClass`
/// properties, composed receivers, arguments that run code and uninitialized properties.
#[test]
fn test_runtime_callable_property_arguments_follow_the_target_mode() {
    let out = compile_and_run(
        r#"<?php
class Node { public int $i = 1; public string $s = "x"; public ?string $n; public ?Node $next = null; }
class Magic { public function __get($name) { return 7; } }
function add(&$x) { $x += 10; }
function show($x) { var_dump($x); }
function first($value, $side) { echo $value, "\n"; }
function both(&$x, $y) { $x .= $y; }
function bump($node) { $node->i += 100; return 5; }
function make() { return new Node; }
function run(string $suffix) {
    $node = new Node; $node->next = new Node; $list = [new Node]; $bag = new stdClass; $bag->c = 5;
    $h = 'add' . $suffix;
    $h($bag->c); $h($bag->fresh); $name = "c"; $h($bag->{$name}); echo $bag->c, " ", $bag->fresh, "\n";
    $h($node->next->i); $h($list[0]->i); echo $node->next->i, " ", $list[0]->i, "\n";
    $h(make()->i); $magic = new Magic; $h($magic->zz); echo $magic->zz, "\n";
    $v = 'show' . $suffix;
    try { $v($node->n); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    $t = 'first' . $suffix; $t($node->i, bump($node)); echo $node->i, "\n";
    $b = 'both' . $suffix; $b($node->s, bump($node)); $b(y: "z", x: $node->s); echo $node->s, "\n";
}
run($argc > 5 ? 'x' : '');
"#,
    );
    assert_eq!(
        out,
        "25 10\n11 11\n7\nTyped property Node::$n must not be accessed before initialization\n1\n101\nx5z\n"
    );
}

/// Behind a receiver of unknown class a runtime callable writes a `stdClass` property only, so
/// `readonly` and `__get` classes behave as they do by value, and a throwing read leaks nothing.
#[test]
fn test_runtime_callable_write_back_respects_the_receiver() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Locked { public function __construct(public readonly string $r = "abc") {} }
class Magic { function __isset($n) { echo "isset\n"; return false; } function __get($n) { echo "get\n"; return 7; } }
class Broken { function __get($n) { throw new Exception("g"); } }
class Holder { public ?Item $item = null; }
class Item { public int $i = 1; }
function bang(&$x) { $x .= "!"; }
function add(&$x) { $x += 10; }
function hidden(mixed $v): mixed { return $v; }
function run(string $suffix) {
    $bang = 'bang' . $suffix; $add = 'add' . $suffix;
    $o = json_decode('{"c":1,"d":{"e":2}}'); $add($o->c); $add($o->d->e); $add($o->fresh); echo $o->c, " ", $o->d->e, " ", $o->fresh, "\n";
    $locked = hidden(new Locked); $bang($locked->r); echo $locked->r, "\n";
    $magic = hidden(new Magic); $add($magic->zz);
    for ($i = 0; $i < 50; $i++) { $broken = new Broken; try { $add($broken->zz); } catch (Exception $e) {} }
    $holder = new Holder; $holder->item = new Item; $add($holder->item->i); echo $holder->item->i, "\n";
}
run($argc > 5 ? 'x' : '');
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "11 12 10\nabc\nget\n11\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An element bound by reference to a global, a static property, a `=&` alias or a typed
/// by-reference parameter joins the same reference set, so each name sees the others' writes.
#[test]
fn test_element_reference_joins_shared_storage() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C { public static $p = "a"; public static int $n = 1; }
$g = "a"; $top = []; $top["k"] = &$g; $top["k"] = "b"; echo $g;
function writeGlobal() { global $g; $g = "c"; } writeGlobal(); echo $top["k"], "\n";
function inFunction() { global $g; $a = [0]; $a[0] = &$g; $g = "d"; echo $a[0]; $l = [&$g]; $l[0] = "e"; echo $g, "\n"; }
inFunction();
function statics() { $y = &C::$p; $a = []; $a["k"] = &$y; $a["k"] = "b"; echo C::$p, $y; $z = &C::$n; $a["n"] = &$z; $a["n"] = 5; echo C::$n, "\n"; }
statics();
function alias() { $z = 1; $y = &$z; $a = ["x" => 0]; $a["k"] = &$z; $a["k"] = 2; echo $z, $y; $y = 3; echo $a["k"], "\n"; }
alias();
function typed(string &$v) { $a = []; $a["k"] = &$v; $a["k"] = "w"; echo $v; $v = "x"; echo $a["k"], "\n"; }
$s = "v"; typed($s); echo $s, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bc\nde\nbb5\n223\nwx\nx\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Which storage a rebound name holds may depend on the path taken, and an element bound to a
/// global or static can itself be passed by reference.
#[test]
fn test_element_reference_follows_the_path_taken() {
    let out = compile_and_run(
        r#"<?php
class C { public static $p = "a"; }
$g = "g";
function maybe($bind) {
    global $g;
    $y = "y"; if ($bind) { $y = &$g; } $a = []; $a["k"] = &$y; $a["k"] = "1"; echo $g, $y, ";";
    $l = "l"; $z = &C::$p; if ($bind) { $z = &$l; } $b = []; $b["k"] = &$z; $b["k"] = "2"; echo C::$p, $l, ";";
}
maybe(false); maybe(true); echo "\n";
function mark(&$s) { $s .= "!"; }
function pass() { global $g; $a = []; $a["k"] = &$g; mark($a["k"]); echo $g; $s = &C::$p; $b = []; $b["k"] = &$s; mark($b["k"]); echo C::$p, "\n"; }
pass();
"#,
    );
    assert_eq!(out, "g1;2l;11;22;\n1!2!\n");
}

/// An array that receives a reference element is held as a hash, so returning it, copying it or
/// storing it in a property keeps the element joined to its source.
#[test]
fn test_array_with_a_reference_element_can_be_returned_and_stored() {
    let out = compile_and_run(
        r#"<?php
class Box { public $p; public array $q = []; public $list = []; public static $s; }
$g = 1;
function undeclared() { $y = 5; $a = [1, 2]; $a[0] = &$y; return $a; }
function bare(): array { $y = 5; $a = [1, 2]; $a[0] = &$y; $b = $a; return $b; }
function branch(bool $c) { $y = 5; $a = [1, 2]; if ($c) { $a[0] = &$y; } return $a; }
function linked() { global $g; $a = [0]; $a[0] = &$g; return $a; }
function store(Box $box) {
    $y = 5;
    $a = [1, 2];
    $a[0] = &$y;
    $box->p = $a;
    $box->q = $a;
    Box::$s = $a;
    $box->list[] = $a;
    $box->list['k'] = $a;
    $y = 8;
}
$closure = function () { $y = 5; $a = [1, 2]; $a[0] = &$y; return $a; };
echo undeclared()[0], bare()[1], branch(false)[0], branch(true)[0], $closure()[1], "\n";
$r = linked();
$g = 7;
echo $r[0], "\n";
$box = new Box;
store($box);
echo $box->p[0], $box->q[1], Box::$s[0], count($box->p), "\n";
echo $box->list[0][0], $box->list['k'][1], "\n";
"#,
    );
    assert_eq!(out, "52152\n7\n8282\n82\n");
}
