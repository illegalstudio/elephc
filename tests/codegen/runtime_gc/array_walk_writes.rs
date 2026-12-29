//! Purpose:
//! Verifies that `array_walk()` and `array_walk_recursive()` callbacks can change arrays whose
//! element type was inferred, wherever the array is stored.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - The typed walkers pass elements by value, so these arrays must be boxed before the walk.
//! - Every program runs under the heap debugger with the EIR optimizer on and off.

use super::static_local_initializers::assert_static_program;
use crate::support::*;

/// By-reference callbacks change local, static, global and captured arrays of any element type.
///
/// The writes were silently lost, and string or string-keyed arrays were refused.
#[test]
fn test_array_walk_writes_reach_variables() {
    assert_static_program(
        r#"<?php
function local() { $a = [3, 4]; array_walk($a, function (&$x) { $x += 1; }); return $a; }
function keyed() { $a = [3, 4]; array_walk($a, function (&$x, $k) { $x = $k * 10 + $x; }); return $a; }
function retyped() { $a = [1, 2]; array_walk($a, function (&$x) { $x = "s$x"; }); return $a; }
function text() { $a = ["x", "yy"]; array_walk($a, function (&$x) { $x = strtoupper($x) . strlen($x); }); return $a; }
function floats() { $a = [1.5, 2.5]; array_walk($a, function (&$x) { $x *= 2; }); return $a; }
function pairs() { $a = ["p" => 1, "q" => 2]; array_walk($a, function (&$x, $k) { $x = $k . $x; }); return $a; }
function nested() { $a = [[2, 1], [3]]; array_walk($a, function (&$x) { $x[] = 9; $x[0] += 1; }); return $a; }
function leaves() { $a = [[1, 2], [3]]; array_walk_recursive($a, function (&$x, $k) { $x = "$k$x"; }); return $a; }
function named() { $a = [3, 4]; array_walk(callback: function (&$x) { $x++; }, array: $a); return $a; }
function kept() { static $s = [1, 2]; array_walk($s, function (&$x) { $x *= 2; }); return $s; }
function shared() { global $g; array_walk($g, function (&$x) { $x++; }); return $g; }
function captured() { $a = [1, 2]; $f = function () use (&$a) { array_walk($a, function (&$x) { $x *= 3; }); }; $f(); return $a; }
function copied() { $a = [1, 2]; $b = $a; array_walk($a, function (&$x) { $x = 0; }); return [$a, $b]; }
function looped() { $a = [1]; for ($i = 0; $i < 3; $i++) { array_walk($a, function (&$x) { $x .= "."; }); $a[] = $i; } return $a; }
function branched(int $n) { $a = [3, 4]; if ($n) { array_walk($a, function (&$x) { $x = "s$x"; }); } $a[] = 5; return $a; }
function thrown() { $a = [1, 2, 3]; try { array_walk($a, function (&$x) { if ($x == 3) { throw new Exception("t"); } $x = "s$x"; }); } catch (Exception $e) { echo $e->getMessage(), "\n"; } return $a; }
$g = [1, 2];
foreach ([local(), keyed(), retyped(), text(), floats(), pairs(), nested(), leaves(), named(), kept(), kept(), shared(), $g, captured(), copied(), looped(), branched(0), branched(1), thrown()] as $r) { echo json_encode($r), "\n"; }
"#,
        "t\n[4,5]\n[3,14]\n[\"s1\",\"s2\"]\n[\"X1\",\"YY2\"]\n[3,5]\n{\"p\":\"p1\",\"q\":\"q2\"}\n[[3,1,9],[4,9]]\n[[\"01\",\"12\"],[\"03\"]]\n[4,5]\n[2,4]\n[4,8]\n[2,3]\n[2,3]\n[3,6]\n[[0,0],[1,2]]\n[\"1...\",\"0..\",\"1.\",2]\n[3,4,5]\n[\"s3\",\"s4\",5]\n[\"s1\",\"s2\",3]\n",
    );
}

/// By-reference callbacks change properties and array elements, and leave copies alone.
#[test]
fn test_array_walk_writes_reach_properties_and_elements() {
    assert_static_program(
        r#"<?php
class Holder {
    public $plain = [1, 2];
    public array $typed = [1, 2];
    public static $shared = [1, 2];
    public $rows = ["k" => [1, 2]];
    public array $deep = [[1]];
    function run() {
        $w = function (&$x) { $x .= "w"; };
        array_walk($this->plain, function (&$x) { $x .= "p"; });
        array_walk($this->typed, function (&$x) { $x .= "t"; });
        array_walk(self::$shared, function (&$x) { $x .= "s"; });
        array_walk($this->rows["k"], $w);
        array_walk($this->deep[0], $w);
        return [$this->plain, $this->typed, self::$shared, $this->rows, $this->deep];
    }
}
function element() { $m = ["a" => ["b" => [1, 2]], "z" => ["b" => [3]]]; $c = $m; array_walk($m["a"]["b"], function (&$x) { $x++; }); return [$m, $c]; }
function rows() { $m = [[1], [2], [3]]; for ($i = 0; $i < 3; $i++) { array_walk($m[$i], function (&$x) use ($i) { $x = "$i$x"; }); } return $m; }
function param(array $m) { $c = $m; array_walk($m[0], function (&$x) { $x .= "s"; }); return [$m, $c]; }
function kept() { static $m = [[1], [2]]; array_walk($m[0], function (&$x) { $x .= "s"; }); return $m; }
foreach ([(new Holder)->run(), element(), rows(), param([[1], 5]), kept(), kept()] as $r) { echo json_encode($r), "\n"; }
"#,
        "[[\"1p\",\"2p\"],[\"1t\",\"2t\"],[\"1s\",\"2s\"],{\"k\":[\"1w\",\"2w\"]},[[\"1w\"]]]\n[{\"a\":{\"b\":[2,3]},\"z\":{\"b\":[3]}},{\"a\":{\"b\":[1,2]},\"z\":{\"b\":[3]}}]\n[[\"01\"],[\"12\"],[\"23\"]]\n[[[\"1s\"],5],[[1],5]]\n[[\"1s\"],[2]]\n[[\"1ss\"],[2]]\n",
    );
}

/// Every way of naming the callback writes: strings, callable arrays, first-class callables,
/// invokable objects, and callables whose signature is only known at run time.
#[test]
fn test_array_walk_writes_for_every_callback_form() {
    assert_static_program(
        r#"<?php
function inc(&$x) { $x++; }
class Steps {
    function __construct(public int $by) {}
    function add(&$x) { $x += $this->by; }
    static function twice(&$x) { $x *= 2; }
    function own() { $a = [1, 2]; array_walk($a, [$this, "add"]); return $a; }
}
class Invoked { function __invoke(&$x) { $x = -$x; } }
function name() { $a = [1, 2]; array_walk($a, "inc"); return $a; }
function first() { $a = [1, 2]; array_walk($a, inc(...)); return $a; }
function byStaticName() { $a = [1, 2]; array_walk($a, "Steps::twice"); array_walk($a, ["Steps", "twice"]); return $a; }
function invoked() { $a = [1, 2]; array_walk($a, new Invoked); return $a; }
function variable() { $f = function (&$x) { $x += 5; }; $a = [1, 2]; array_walk($a, $f); return $a; }
function opaque(callable $c) { $a = [1, 2]; array_walk($a, $c); return $a; }
function selected(bool $b) { $l = new Steps(1); $r = new Steps(5); $a = [1, 2]; array_walk($a, $b ? $l->add(...) : $r->add(...)); return $a; }
foreach ([(new Steps(3))->own(), name(), first(), byStaticName(), invoked(), variable(), opaque(function (&$x) { $x++; }), opaque(function ($x) { $x++; }), selected(true), selected(false)] as $r) { echo json_encode($r), "\n"; }
"#,
        "[4,5]\n[2,3]\n[2,3]\n[4,8]\n[-1,-2]\n[6,7]\n[2,3]\n[1,2]\n[2,3]\n[6,7]\n",
    );
}

/// A callback read from an untyped property writes, and keeps the function's inferred result.
///
/// The checker had no signature for it and dropped the call's result, so `callAll()` returned
/// its string converted to `int`.
#[test]
fn test_array_walk_with_a_callback_from_a_property() {
    assert_static_program(
        r#"<?php
class Slot { public $cb; }
function slot($cb) { $s = new Slot; $s->cb = $cb; return $s; }
function callAll($s) { $a = [1, 2]; array_walk($a, $s->cb); return implode(",", $a) . "\n"; }
function leaves($s) { $a = [[1], [2]]; array_walk_recursive($a, $s->cb); return json_encode($a) . "\n"; }
$write = slot(function (&$x) { $x .= "w"; });
$read = slot(function ($x) { echo $x; });
echo callAll($write), callAll($read), leaves($write), leaves($read);
"#,
        "1w,2w\n121,2\n[[\"1w\"],[\"2w\"]]\n12[[1],[2]]\n",
    );
}

/// Elements that belong to a reference set are written through the reference.
///
/// The boxed walker read their reference cell as the value and crashed.
#[test]
fn test_array_walk_writes_through_reference_elements() {
    assert_static_program(
        r#"<?php
function afterForeach() { $a = [1, 2]; foreach ($a as &$v) { $v++; } unset($v); array_walk($a, function (&$x) { $x .= "w"; }); return $a; }
function repeated() { $a = [1, 2]; for ($i = 0; $i < 2; $i++) { foreach ($a as &$v) { $v .= "f"; } unset($v); array_walk($a, function (&$x) { $x .= "w"; }); } return $a; }
function shared(array $a) { $q = [5, 6]; $z = "s"; $a[0] = &$q; $a["k"] = &$z; array_walk_recursive($a, function (&$x) { $x .= "w"; }); return [$a, $q, $z]; }
foreach ([afterForeach(), repeated(), shared([1, 2])] as $r) { echo json_encode($r), "\n"; }
"#,
        "[\"2w\",\"3w\"]\n[\"1fwfw\",\"2fwfw\"]\n[{\"0\":[\"5w\",\"6w\"],\"1\":\"2w\",\"k\":\"sw\"},[\"5w\",\"6w\"],\"sw\"]\n",
    );
}

/// A callback that only reads walks arrays of any element type and leaves the array's type alone.
///
/// Arrays of objects and nested arrays leaked and crashed in a loop, other element types were
/// refused, and `array_walk_recursive()` typed each leaf as the array holding it.
#[test]
fn test_array_walk_by_value_visits_every_element_type() {
    assert_static_program(
        r#"<?php
class Item { public int $n = 1; }
function objects() { $a = [new Item, new Item]; for ($i = 0; $i < 3; $i++) { array_walk($a, function ($x) { $x->n++; }); } return $a[0]->n + $a[1]->n; }
function rows() { $a = [["k" => 1], ["k" => 3]]; for ($i = 0; $i < 3; $i++) { array_walk($a, function ($x, $k) { echo $k, $x["k"]; }); } return $a; }
function scalars() {
    $a = ["x", "y"]; $b = [1.5, 2.5]; $c = ["k" => 1, "z" => 2]; $d = [1, "m", null]; $e = [true, false];
    foreach ([0, 1] as $i) {
        array_walk($a, function ($x, $k) { echo $x, $k; });
        array_walk($b, function ($x) { echo $x; });
        array_walk($c, function ($x, $k) { echo $k, $x; });
        array_walk($d, function ($x) { echo $x; });
        array_walk($e, function ($x) { echo $x ? "t" : "f"; });
    }
    return [$a, $b, $c, $d, $e];
}
function leaves() { $a = [1, 2]; $b = [["k" => "v"], ["k" => "w"]]; $c = [[1, 2], [3]]; $s = 0; $p = function ($x, $k) { echo $k, $x; }; array_walk_recursive($a, $p); array_walk_recursive($b, $p); array_walk_recursive($c, function ($x) use (&$s) { $s += $x; }); return [$a, $b, $s]; }
function thrown() { $a = [["x"], ["y"]]; try { array_walk($a, function ($x) { throw new Exception($x[0]); }); } catch (Exception $e) { echo $e->getMessage(); } return $a; }
function aliased() { $a = ["x", "y"]; $r = &$a; array_walk($a, function ($x) { echo $x; }); $r[] = "z"; return $a; }
foreach (["objects", "rows", "scalars", "leaves", "thrown", "aliased"] as $f) { echo json_encode($f()), "\n"; }
"#,
        "8\n011301130113[{\"k\":1},{\"k\":3}]\nx0y11.52.5k1z21mtfx0y11.52.5k1z21mtf[[\"x\",\"y\"],[1.5,2.5],{\"k\":1,\"z\":2},[1,\"m\",null],[true,false]]\n0112kvkw[[1,2],[{\"k\":\"v\"},{\"k\":\"w\"}],6]\nx[[\"x\"],[\"y\"]]\nxy[\"x\",\"y\",\"z\"]\n",
    );
}

/// Elements changed before the callback throws stay changed in a walked property or element.
///
/// They were lost, because the array walked in a temporary was stored only after a normal
/// return. What an argument or a callback that only reads does to the same property is kept too.
#[test]
fn test_array_walk_keeps_changes_made_before_a_throw() {
    assert_static_program(
        r#"<?php
class P { public $u = [1, 2, 3]; public array $d = [1, 2, 3]; public ?array $o = [1, 2, 3]; public static $s = [1, 2, 3]; public $m = ["k" => [1, 2, 3]]; public ?P $n = null; }
class Q { public $u = [1, 2, 3]; }
function inc(&$x) { if ($x == 3) { throw new RuntimeException("t"); } $x = "s$x"; }
function pairs(): callable { return function (&$x) { if ($x === 3) { throw new RuntimeException("p"); } $x = ["was", $x]; }; }
function places() {
    $p = new P; $p->n = new P; $before = $p->u; $a = [[1, 2, 3], [4]]; $copy = $a; static $c = ["k" => [1, 2, 3]];
    foreach ([0, 1] as $i) { try { array_walk($p->u, "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); } }
    try { array_walk($p->d, "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); }
    try { array_walk($p->o, "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); }
    try { array_walk(P::$s, "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); }
    try { array_walk($p->n->d, "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); }
    try { array_walk($c["k"], "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); }
    try { array_walk($a[0], "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); } finally { echo "F"; }
    try { array_walk_recursive($p->m, "inc"); } catch (RuntimeException $e) { echo $e->getMessage(); }
    return [$p, $before, P::$s, $c, $a, $copy];
}
function unknown_callback() { $q = new Q; try { array_walk($q->u, pairs()); } catch (Exception $e) { echo $e->getMessage(); } return $q->u; }
function walk_all(P $p) { foreach ([1, 2] as $v) { foreach ([$p] as $o) { array_walk($o->u, "inc"); } } }
function uncaught_here() { $p = new P; try { walk_all($p); } catch (Exception $e) { echo $e->getMessage(); } return $p->u; }
function returning(P $p) { foreach (["a", "b"] as $s) { try { array_walk($p->d, "inc"); } finally { return $s . $p->d[0]; } } }
function from_finally() { $p = new P; return [returning($p), returning($p), $p->d]; }
class Own {
    public $u = [1, 2]; public array $d = [1, 2];
    function bad(): callable { $this->u[] = 7; $this->d[] = 7; throw new Exception("b"); }
    function run() {
        try { array_walk($this->u, $this->bad()); } catch (Exception $e) { echo $e->getMessage(); }
        try { array_walk($this->d, $this->bad()); } catch (Exception $e) { echo $e->getMessage(); }
        try { array_walk($this->d, function ($x) { $this->d[] = $x; if ($x == 2) { throw new Exception("v"); } }); } catch (Exception $e) { echo $e->getMessage(); }
        return [$this->u, $this->d];
    }
}
function own_changes() { return (new Own)->run(); }
foreach (["places", "unknown_callback", "uncaught_here", "from_finally", "own_changes"] as $f) { echo json_encode($f()), "\n"; }
"#,
        "ttttttttFt[{\"u\":[\"ss1\",\"ss2\",3],\"d\":[\"s1\",\"s2\",3],\"o\":[\"s1\",\"s2\",3],\"m\":{\"k\":[\"s1\",\"s2\",3]},\"n\":{\"u\":[1,2,3],\"d\":[\"s1\",\"s2\",3],\"o\":[1,2,3],\"m\":{\"k\":[1,2,3]},\"n\":null}},[1,2,3],[\"s1\",\"s2\",3],{\"k\":[\"s1\",\"s2\",3]},[[\"s1\",\"s2\",3],[4]],[[1,2,3],[4]]]\np[[\"was\",1],[\"was\",2],3]\nt[\"s1\",\"s2\",3]\n[\"as1\",\"ass1\",[\"ss1\",\"ss2\",3]]\nbbv[[1,2,7,7],[1,2,7,7,1,2]]\n",
    );
}

/// A callback known to write is refused on an array that shares typed storage with a reference.
#[test]
fn test_array_walk_refuses_to_write_an_aliased_typed_array() {
    let source = "<?php function f() { $a = [3, 4]; $r = &$a; array_walk($a, function (&$x) { $x++; }); return $r; } echo count(f());";
    let error = compile_cli_file_with_flags_expect_failure(source, &[]);
    assert!(error.contains("array_walk() cannot pass the elements of this array by reference"), "{error}");
}

/// An aliased typed array still walks with a callback that only reads, known or not.
#[test]
fn test_array_walk_reads_an_aliased_array() {
    let source = r#"<?php
class Slot { public $cb; }
function known() { $a = [3, 4]; $r = &$a; array_walk($a, function ($x) { echo $x; }); return count($r); }
function unknown(Slot $s) { $a = [3, 4]; $r = &$a; array_walk($a, $s->cb); return count($r); }
$s = new Slot; $s->cb = function ($x) { echo $x; };
echo known(), unknown($s);
"#;
    assert_eq!(compile_and_run(source), "342342");
}
