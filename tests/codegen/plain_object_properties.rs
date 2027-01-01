//! Purpose:
//! Regression tests for objects that are not `Traversable`: `foreach` over their properties
//! and the removal of an untyped property by `unset()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through Rust's test harness.
//!
//! Key details:
//! - Expected text is PHP 8.3's output for the same program.
//! - The loops run repeatedly under the heap checker because the property projection is an
//!   owned temporary.

use crate::support::*;

/// A `mixed` or statically plain object iterates the properties visible from the loop's scope,
/// while generators and `IteratorAggregate` keep the iterator protocol.
#[test]
fn test_foreach_over_plain_objects_visits_visible_properties() {
    let source = r#"<?php
class O { public $a = 1; protected $p = 2; private $s = 3; public $b = "two"; public int $u;
  function walk(mixed $x) { foreach ($x as $k => $v) echo "$k=$v;"; echo "\n"; } }
function get(mixed $x) { foreach ($x as $k => $v) { echo "$k=", is_array($v) ? "arr" : $v, ";"; } echo "\n"; }
class It implements IteratorAggregate { function getIterator(): Iterator { return new ArrayIterator([7, 8]); } }
function gen() { yield 1; yield 2; }
for ($i = 0; $i < 3; $i++) {
  get(new O()); (new O())->walk(new O()); get(new It()); get(gen());
  $s = new stdClass(); $s->x = str_repeat('q', 2); $s->{'10'} = [1]; get($s);
  foreach (new O() as $k => $v) echo "$k "; echo "\n";
  foreach (new O() as $v) { if ($v) break; }
}
"#;
    let round = "a=1;b=two;\na=1;p=2;s=3;b=two;\n0=7;1=8;\n0=1;1=2;\nx=qq;10=arr;\na b \n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, round.repeat(3));
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// `unset()` removes an untyped property from `var_dump()` and `json_encode()`, a typed one
/// stays listed as uninitialized, and a later write brings the property back.
#[test]
fn test_unset_untyped_property_disappears_from_dumps_and_json() {
    let source = r#"<?php
class O { public $a = 1; public $s = "x"; public ?int $t = 3; }
$o = new O(); unset($o->a, $o->t);
var_dump($o); echo json_encode($o), "\n";
$o->a = 5; unset($o->s); echo json_encode($o), "\n";
"#;
    let out = compile_and_run(source);
    assert_eq!(
        out,
        "object(O)#1 (1) {\n  [\"s\"]=>\n  string(1) \"x\"\n  [\"t\"]=>\n  uninitialized(?int)\n}\n{\"s\":\"x\"}\n{\"a\":5}\n"
    );
}

/// `foreach` over a plain object reads each property when its turn arrives, so writes, additions
/// and removals made by the body are seen, and the walk leaves a clean heap on every exit.
#[test]
fn test_foreach_over_a_plain_object_reads_live_properties() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Plain { public $a = 1; public $b = 2; public $c = 3; }
class Late { public int $x = 1; public int $y; public $z = 3; }
function walk($o) {
    foreach ($o as $k => $v) {
        echo "$k=$v ";
        if ($k === "a") { $o->b = 20; }
    }
    echo "|";
}
function late($o) {
    foreach ($o as $k => $v) {
        echo "$k=$v ";
        if ($k === "x") { $o->y = 2; }
    }
    echo "|";
}
function decoded() { return json_decode('{"a":1,"b":2,"c":3}'); }
function first($o) { foreach ($o as $v) { return $v; } return 0; }
function fail($o) { foreach ($o as $v) { throw new Exception("stop"); } }

walk(new Plain());
walk(decoded());
late(new Late());

$m = decoded();
foreach ($m as $k => $v) {
    echo "$k=$v ";
    if ($k === "a") { unset($m->a); unset($m->b); $m->d = 4; }
}
echo "|";

$grow = new stdClass;
$grow->p0 = 0;
foreach ($grow as $k => $v) {
    if ($v < 40) { $grow->{"p" . ($v + 1)} = $v + 1; }
}
echo $k, "=", $v, "|";

foreach (decoded() as $v) { foreach (new Plain() as $w) { echo $v, $w; break; } }
echo "|", first(new Plain()), first(decoded());
try { fail(new Plain()); } catch (Exception $e) { echo $e->getMessage(); }
try { fail(decoded()); } catch (Exception $e) { echo $e->getMessage(); }
$e = null;
"#,
    );
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "a=1 b=20 c=3 |a=1 b=20 c=3 |x=1 y=2 z=3 |a=1 c=3 d=4 |p40=40|112131|11stopstop"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A receiver typed only as `object` accepts every property mutation PHP allows.
#[test]
fn test_property_mutations_on_a_receiver_typed_object() {
    let out = compile_and_run(
        r#"<?php
class Bag { public $n = 1; public $list = []; public $gone = 1; public $also = 1; public $ref = 1; }
function set(mixed &$v) { $v = 9; }
function edit(object $o) {
    $o->n = 2; $o->n += 3; $o->n++;
    $o->list[] = 4;
    unset($o->gone);
    $name = 'also';
    unset($o->$name);
    $r = &$o->ref; $r = 7;
    echo $o->n, ';', $o->list[0], ';', $o->ref, ';';
    set($o->ref);
    echo $o->ref, ';';
}
$b = new Bag;
edit($b);
echo json_encode($b);
"#,
    );
    assert_eq!(out, r#"6;4;7;9;{"n":6,"list":[4],"ref":9}"#);
}

/// A walk over a plain object holds no copy of unvisited properties, so unsetting one runs its
/// destructor at once.
#[test]
fn test_foreach_over_a_plain_object_does_not_delay_destructors() {
    let out = compile_and_run(
        r#"<?php
class D { function __destruct() { echo "D;"; } }
class A { public $a = 1; public $b; public $c = 's'; }
function run() {
    $o = new A;
    $o->b = new D;
    foreach ($o as $k => $v) {
        echo $k, ';';
        if ($k === 'a') { unset($o->b); echo 'after;'; }
    }
}
run();
"#,
    );
    assert_eq!(out, "a;D;after;c;");
}
