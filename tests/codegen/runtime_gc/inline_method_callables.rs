//! Purpose:
//! Lifetime of the receiver held by `$object->method(...)` for methods the backend implements inline.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5; each program must end without a leak.

use crate::support::*;

/// The closure outlives the function that made it, and frees its exception exactly once.
#[test]
fn test_returned_exception_callable_keeps_its_receiver() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class My extends Exception { function __destruct() { echo "~", $this->getMessage(), " "; } }
function make($m) { $e = new My($m); return $e->getMessage(...); }
function tmp($m) { return (new My($m))->getMessage(...); }
function param(My $e) { return $e->getMessage(...); }
function held($m) { $e = new My($m); $f = $e->getMessage(...); }
$f = make('a'); $junk = str_repeat('x', 30); echo $f(), "\n"; unset($f); echo "1\n";
$f = tmp('b'); $junk = [1, 2]; echo $f(), "\n"; unset($f); echo "2\n";
$e = new My('c'); $f = param($e); unset($e); echo 'alive ', $f(), "\n"; $f = null; echo "3\n";
held('d'); echo "4\n";
for ($i = 0; $i < 3; $i++) { $f = make("l$i"); echo $f(), ' '; } unset($f); echo "5\n";
function cond($b) { $e = new My('e'); if ($b) { return $e->getLine(...); } return $e->getCode(...); }
echo cond(true)() > 0 ? 'y' : 'n', cond(false)(), "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        "a\n",
        "~a 1\n",
        "b\n",
        "~b 2\n",
        "alive c\n",
        "~c 3\n",
        "~d 4\n",
        "l0 ~l0 l1 ~l1 l2 ~l2 5\n",
        "~e y~e 0\n",
    ));
}

/// Generators, SPL objects and reflectors stay alive through a returned method closure.
#[test]
fn test_returned_coroutine_and_object_callables_keep_their_receiver() {
    let out = compile_and_run_with_heap_debug(r##"<?php
function gen() { yield 1; yield 2; }
function g() { $g = gen(); return $g->current(...); } $c = g(); $j = [3, 4]; echo $c(), "\n";
function o() { $o = new ArrayObject([1, 2, 3]); return $o->count(...); } $c = o(); $j = [5]; echo $c(), "\n";
function r() { $o = new ReflectionClass('ArrayObject'); return $o->getName(...); } $c = r(); $j = [5]; echo $c(), "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        "1\n",
        "3\n",
        "ArrayObject\n",
    ));
}

/// Loops, catches, thrown exits, fibers and a receiver typed by an interface.
#[test]
fn test_method_callables_in_lists_catches_and_interfaces() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class My extends Exception { function __destruct() { echo "~", $this->getMessage(), " "; } }
function gen() { yield 1; yield 2; }
class Box { public $e; function __construct($m) { $this->e = new My($m); } function get() { return $this->e->getMessage(...); } }
function all($list) { $out = []; foreach ($list as $m) { $e = new My($m); $out[] = $e->getMessage(...); } return $out; }
foreach (all(['p', 'q', 'r']) as $f) echo $f(); echo "\n"; unset($f); echo "1\n";
function pick(Throwable $t) { return $t->getMessage(...); } $f = pick(new My('i')); $j = [1]; echo $f(), "\n"; $f = null; echo "2\n";
function str() { $e = new Exception('s'); return $e->__toString(...); } $f = str(); $j = [1, 2]; echo substr($f(), 0, 12), "\n";
function fib() { $f = new Fiber(function () { return 4; }); $f->start(); return [$f->isTerminated(...), $f->getReturn(...)]; } $p = fib(); $j = [3]; echo json_encode($p[0]()), $p[1](), "\n";
function send() { $g = gen(); $g->current(); return $g->next(...); } $n = send(); $n(); echo "ok\n";
$box = new Box('z'); $f = $box->get(); unset($box); echo $f(), "\n"; unset($f); echo "3\n";
function thrower() { $e = new My('w'); $f = $e->getMessage(...); throw new Exception($f()); } try { thrower(); } catch (Exception $x) { echo $x->getMessage(), "\n"; } unset($x); echo "4\n";
function caught() { try { throw new My('c'); } catch (My $e) { return $e->getMessage(...); } } $f = caught(); $j = [7]; echo $f(), "\n"; unset($f); echo "5\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        "pqr~p ~q \n",
        "~r 1\n",
        "i\n",
        "~i 2\n",
        "Exception: s\n",
        "true4\n",
        "ok\n",
        "z\n",
        "~z 3\n",
        "~w w\n",
        "4\n",
        "c\n",
        "~c 5\n",
    ));
}
