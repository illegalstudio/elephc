//! Purpose:
//! End-to-end tests for resuming running or finished generators, and for `Fiber::suspend()`
//! inside a generator body.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through Rust's test harness.
//!
//! Key details:
//! - Expected texts are PHP 8.3's output for the same program.
//! - The running-generator cases reach the generator through an object property, since the
//!   body cannot capture the variable it is being assigned to.

use crate::support::*;

/// Traversing, rewinding or throwing into a finished or advanced generator raises as in PHP.
#[test]
fn test_finished_and_advanced_generators_raise() {
    let out = compile_and_run(r##"<?php
class H { public Generator $g; }
function t($f){ try { $f(); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function g(){ yield 1; yield 2; return 3; }
echo "-- finished foreach\n"; $x=g(); foreach($x as $v){} t(function() use($x){ foreach($x as $v) echo $v; });
echo "-- finished rewind\n"; t(function() use($x){ $x->rewind(); });
echo "-- one yield finished\n"; $y=(function(){ yield 1; })(); $y->current(); $y->next(); t(function() use($y){ $y->rewind(); }); t(function() use($y){ foreach($y as $v){} });
echo "-- no yield\n"; $n=(function(){ if (0) yield; })(); t(function() use($n){ $n->rewind(); }); t(function() use($n){ $n->rewind(); foreach($n as $v){} }); t(function() use($n){ $n->next(); $n->send(1); });
echo "-- advanced\n"; $a=g(); $a->next(); t(function() use($a){ $a->rewind(); }); t(function() use($a){ foreach($a as $v) echo $v; });
echo "-- at first\n"; $a=g(); $a->current(); t(function() use($a){ $a->rewind(); foreach($a as $v) echo $v; echo "\n"; });
echo "-- throw on finished\n"; t(function() use($x){ $x->throw(new Exception("boom")); });
echo "-- send/next finished\n"; t(function() use($x){ var_dump($x->send(1), $x->next(), $x->current(), $x->key(), $x->valid()); });
"##);
    assert_eq!(out, r##"-- finished foreach
Exception: Cannot traverse an already closed generator
-- finished rewind
Exception: Cannot rewind a generator that was already run
-- one yield finished
Exception: Cannot rewind a generator that was already run
Exception: Cannot traverse an already closed generator
-- no yield
no error
Exception: Cannot traverse an already closed generator
no error
-- advanced
Exception: Cannot rewind a generator that was already run
Exception: Cannot rewind a generator that was already run
-- at first
12
no error
-- throw on finished
Exception: boom
-- send/next finished
NULL
NULL
NULL
NULL
bool(false)
no error
"##);
}

/// Every method that would resume a running generator raises, and the readers report its state.
#[test]
fn test_running_generator_cannot_be_resumed() {
    let out = compile_and_run(r##"<?php
class H { public Generator $g; }
function t($f){ try { $f(); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function g(){ yield 1; yield 2; return 3; }
echo "-- running\n"; foreach (["next","send","throw","current","key","valid","rewind","getReturn","foreach"] as $m) { $w=new H; $gen = (function() use($w,$m) { echo "$m: "; t(function() use($w,$m){ if ($m==="send") $w->g->send(1); elseif ($m==="throw") $w->g->throw(new Exception("in")); elseif ($m==="foreach") { foreach($w->g as $v){} } elseif ($m==="next") var_dump($w->g->next()); elseif ($m==="current") var_dump($w->g->current()); elseif ($m==="key") var_dump($w->g->key()); elseif ($m==="valid") var_dump($w->g->valid()); elseif ($m==="rewind") var_dump($w->g->rewind()); else var_dump($w->g->getReturn()); }); yield 1; yield 2; })(); $w->g = $gen; $gen->current(); }
echo "-- running after second\n"; $w=new H; $gen=(function() use($w){ yield 1; t(function() use($w){ $w->g->rewind(); }); t(function() use($w){ foreach($w->g as $v){} }); yield 2; })(); $w->g=$gen; $gen->current(); $gen->next();
echo "-- yield from self\n"; $h=new H; $gen=(function() use($h){ yield 1; $s=$h->g; yield from $s; })(); $h->g=$gen; t(function() use($gen){ foreach($gen as $v) echo $v; });
"##);
    assert_eq!(out, r##"-- running
next: Error: Cannot resume an already running generator
send: Error: Cannot resume an already running generator
throw: Error: Cannot resume an already running generator
current: Error: Cannot resume an already running generator
key: Error: Cannot resume an already running generator
valid: Error: Cannot resume an already running generator
rewind: Error: Cannot resume an already running generator
getReturn: Error: Cannot resume an already running generator
foreach: Error: Cannot resume an already running generator
-- running after second
Exception: Cannot rewind a generator that was already run
Exception: Cannot rewind a generator that was already run
-- yield from self
1Error: Impossible to yield from the Generator being currently run
"##);
}

/// `yield from` over finished or advanced generators, escaped throws and early `getReturn()`.
#[test]
fn test_yield_from_closed_generator_raises() {
    let out = compile_and_run(r##"<?php
class H { public Generator $g; }
function t($f){ try { $f(); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function g(){ yield 1; yield 2; return 3; }
echo "-- yield from finished\n"; $f=g(); foreach($f as $v){} t(function() use($f){ $o=(function() use($f){ $r = yield from $f; echo $r; })(); foreach($o as $v) echo $v; echo "\n"; });
echo "-- yield from advanced\n"; $f=g(); $f->next(); t(function() use($f){ $o=(function() use($f){ yield from $f; })(); foreach($o as $v) echo $v; echo "\n"; });
echo "-- throw escaped\n"; $e=(function(){ yield 1; throw new Exception("x"); })(); t(function() use($e){ foreach($e as $v){} }); t(function() use($e){ foreach($e as $v){} }); t(function() use($e){ var_dump($e->getReturn()); }); t(function() use($e){ $e->rewind(); });
echo "-- getReturn unfinished\n"; $q=g(); t(function() use($q){ $q->getReturn(); });
"##);
    assert_eq!(out, r##"-- yield from finished
Error: Generator passed to yield from was aborted without proper return and is unable to continue
-- yield from advanced
2
no error
-- throw escaped
Exception: x
Exception: Cannot traverse an already closed generator
Exception: Cannot get return value of a generator that hasn't returned
Exception: Cannot rewind a generator that was already run
-- getReturn unfinished
Exception: Cannot get return value of a generator that hasn't returned
"##);
}

/// The body can catch the error raised for resuming itself and keep yielding.
#[test]
fn test_running_generator_error_is_catchable_in_body() {
    let out = compile_and_run(r##"<?php
class H { public ?Generator $g = null; }
function g(){ yield 1; yield 2; }
$x=g(); foreach($x as $v){} try { foreach($x as $v){} } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$h=new H; $gen=(function() use($h){ yield 1; try { $h->g->throw(new Exception("z")); } catch (Error $e) { echo "E\n"; } yield 2; })(); $h->g=$gen; foreach($gen as $v) echo $v,"\n";
$h=new H; $gen=(function() use($h){ try { foreach($h->g as $x){} } catch (Error $e) { echo $e->getMessage(),"\n"; } yield 2; })(); $h->g=$gen; foreach($gen as $v) echo $v,"\n";
function inner(){ yield 1; yield 2; } $i=inner(); $i->current(); $o=(function() use($i){ yield from $i; })(); foreach($o as $v) echo $v; echo "\n"; 
$i=inner(); $o=(function() use($i){ try { $i->next(); } catch (Error $e) {echo $e->getMessage();} yield 0; })(); $o->current(); echo "\n";
// send/next on delegating generator while inner running
$h=new H; $o=(function() use($h){ $in=(function() use($h){ try { $h->g->next(); } catch (Error $e) { echo $e->getMessage(),"\n"; } yield 5; })(); yield from $in; })(); $h->g=$o; foreach($o as $v) echo $v,"\n";
"##);
    assert_eq!(out, r##"Cannot traverse an already closed generator
1
E
2
Cannot resume an already running generator
2
12

Cannot resume an already running generator
5
"##);
}

/// Running and closed checks apply while a generator delegates with `yield from`.
#[test]
fn test_delegating_generator_guards() {
    let out = compile_and_run(r##"<?php
class H { public ?Generator $g = null; }
$h = new H; $gen=(function() use($h){ try { $h->g->send(1); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } try { $h->g->next(); } catch (Error $e) { echo $e->getMessage(), "\n"; } yield 2; })(); $h->g=$gen; var_dump($gen->current());
"##);
    assert_eq!(out, r##"Error: Cannot resume an already running generator
Cannot resume an already running generator
int(2)
"##);
}

/// `Fiber::suspend()` in a generator body suspends the enclosing Fiber and resumes there.
#[test]
fn test_fiber_suspend_inside_generator() {
    let out = compile_and_run(r##"<?php
function g(){ echo "in gen\n"; $x = Fiber::suspend("s1"); echo "got $x\n"; $c = Fiber::getCurrent(); echo get_class($c), "\n"; yield 1; }
$f = new Fiber(function(){ foreach (g() as $v) echo "v=$v\n"; return 9; });
$r = $f->start(); echo "r=$r\n"; $f->resume("R"); echo $f->getReturn(), "\n";
try { foreach (g() as $v) {} } catch (FiberError $e) { echo $e->getMessage(), "\n"; }
"##);
    assert_eq!(out, r##"in gen
r=s1
got R
Fiber
v=1
9
in gen
Cannot suspend outside of a fiber
"##);
}

/// A generator being destroyed cannot switch its Fiber away, and a destroyed Fiber unwinds it.
#[test]
fn test_fiber_suspend_during_generator_destruction() {
    let out = compile_and_run(r##"<?php
function g(){ try { yield 1; } finally { echo "gfin before\n"; try { Fiber::suspend("in-finally"); echo "after\n"; } catch (FiberError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } } }
$f = new Fiber(function(){ $x = g(); foreach($x as $v) { break; } unset($x); echo "unset done\n"; });
$r = $f->start(); echo "r=$r\n"; if ($f->isSuspended()) $f->resume(); echo "end\n";
function h(){ try { Fiber::suspend(1); } finally { echo "h finally\n"; } yield 1; }
$f = new Fiber(function(){ try { foreach(h() as $v) {} } finally { echo "fiber finally\n"; } });
$f->start(); unset($f); echo "after unset\n";
"##);
    assert_eq!(out, r##"gfin before
FiberError: Cannot switch fibers in current execution context
unset done
r=
end
h finally
fiber finally
after unset
"##);
}

/// Iterator functions, nested delegation and Fiber resume, throw and destruction through generators.
#[test]
fn test_generator_limits_with_iterator_functions_and_nested_fibers() {
    let out = compile_and_run(r##"<?php
class Box { public Generator $g; }
function g(){ yield 1; yield 2; return 3; }
function f(...$a){ return count($a); }
function t($f){ try { $f(); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
{
$x = g(); foreach ($x as $v) {}
t(function() use ($x) { iterator_to_array($x); });
t(function() use ($x) { iterator_count($x); });
t(function() use ($x) { foreach ($x as $v) {} });
t(function() use ($x) { $x->rewind(); });
t(function() use ($x) { $x->send(str_repeat("a", 10)); });
t(function() use ($x) { $x->throw(new Exception("boom")); });
var_dump($x->current(), $x->key(), $x->getReturn());
$y = g(); $y->next(); var_dump($y->current()); t(function() use ($y) { iterator_to_array($y); }); t(function() use ($y) { $y->getReturn(); });
$n = g(); $n->current(); var_dump(iterator_to_array($n));
$b = new Box; $gen = (function() use ($b) { try { $b->g->send(str_repeat("b", 10)); } catch (Error $e) { echo $e->getMessage(), "\n"; } try { $b->g->throw(new Exception("x")); } catch (Error $e) { echo $e->getMessage(), "\n"; } try { $s = $b->g; yield from $s; } catch (Error $e) { echo $e->getMessage(), "\n"; } yield 1; })(); $b->g = $gen; foreach ($gen as $v) echo $v, "\n"; unset($b, $gen);
$fb = new Fiber(function() { $h = (function() { try { Fiber::suspend("in"); echo "never\n"; yield 1; } finally { echo "gen finally\n"; } })(); try { foreach ($h as $v) {} } finally { echo "fiber finally\n"; } echo "never\n"; });
echo $fb->start(), "\n"; unset($fb); echo "unset\n";
$fb = new Fiber(function() { $outer = (function() { $in = (function() { try { $got = Fiber::suspend("deep"); echo "got $got\n"; Fiber::suspend("again"); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; } yield 2; return 5; })(); $r = yield from $in; echo "r=$r\n"; })(); foreach ($outer as $v) echo "v=$v\n"; return "end"; });
echo $fb->start(), "\n"; echo $fb->resume("one"), "\n"; $fb->throw(new Exception("thrown")); echo $fb->getReturn(), "\n";
$fb = new Fiber(function() { $h = (function() { try { yield 1; } finally { try { Fiber::suspend(1); } catch (FiberError $e) { echo $e->getMessage(), "\n"; } } })(); foreach ($h as $v) { break; } unset($h); });
$fb->start(); echo $fb->isTerminated() ? "done\n" : "not\n";
$fb = new Fiber(function() { $h = (function() { try { Fiber::suspend(1); } finally { yield 5; } yield 1; })(); foreach ($h as $v) {} });
$fb->start(); t(function() use (&$fb) { $fb = null; });
}
"##);
    assert_eq!(out, r##"Exception: Cannot traverse an already closed generator
Exception: Cannot traverse an already closed generator
Exception: Cannot traverse an already closed generator
Exception: Cannot rewind a generator that was already run
no error
Exception: boom
NULL
NULL
int(3)
int(2)
Exception: Cannot rewind a generator that was already run
Exception: Cannot get return value of a generator that hasn't returned
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
Cannot resume an already running generator
Cannot resume an already running generator
Impossible to yield from the Generator being currently run
1
in
gen finally
fiber finally
unset
deep
got one
again
caught thrown
v=2
r=5
end
Cannot switch fibers in current execution context
done
no error
"##);
}

/// Suspending, resuming and destroying generators inside Fibers leaves nothing allocated.
#[test]
fn test_generator_suspensions_release_yielded_values() {
    let out = compile_and_run_with_heap_debug(r##"<?php
function g() { $sent = yield 1; yield 2; return $sent; }
for ($i = 0; $i < 20; $i++) {
    $a = g(); $a->current(); unset($a);
    $b = g(); foreach ($b as $k => $v) {}
    try { foreach ($b as $v) {} } catch (Exception $e) {}
    try { $b->rewind(); } catch (Exception $e) {}
    $b->send(str_repeat("a", 30)); unset($b);
    $f = new Fiber(function () { $h = (function () { $x = Fiber::suspend(str_repeat("b", 30)); yield $x; })(); foreach ($h as $v) {} });
    $f->start(); $f->resume(str_repeat("c", 30)); unset($f);
    $f = new Fiber(function () { $h = (function () { try { Fiber::suspend(str_repeat("d", 30)); } finally {} yield 1; })(); foreach ($h as $v) {} });
    $f->start(); unset($f);
}
echo "ok\n";
"##);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r##"ok
"##, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `send()` and `throw()` leave the caller's value alive, whether it is delivered, ignored or refused.
#[test]
fn test_generator_send_borrows_its_argument() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class H { public ?Generator $g = null; }
function g(){ $a = []; while (true) { $x = yield count($a); $a[] = $x; echo $x, "\n"; } }
function s(Generator $g, mixed $v): void { $g->send($v); $g->send($v); echo $v, "\n"; }
for ($i = 0; $i < 3; $i++) {
    $x = g(); $x->current(); $v = str_repeat("q", 20) . $i; s($x, $v); $w = str_repeat("r", 20); echo $v, $w, "\n";
    var_dump($x->send($v), $x->send(str_repeat("z", 5)), $x->send($i), $x->send($i + 1));
    $m = [$x]; var_dump($m[0]->send($v));
    $mix = $argc > 0 ? $x : 1; var_dump($mix->send($v));
    echo $v, "\n";
    $gen = (function() { try { yield 1; } catch (Exception $e) { echo "c ", $e->getMessage(), "\n"; yield 2; } })(); $gen->current(); $ex = new Exception("ex$i"); var_dump($gen->throw($ex)); echo $ex->getMessage(), "\n";
    $done = (function() { yield 1; })(); foreach ($done as $u) {} var_dump($done->send($v), $done->send("lit"), $done->send(str_repeat("k", 9))); echo $v, "\n";
    $h = new H; $r = (function() use ($h, $v) { foreach ([$v, "lit", str_repeat("m", 4), 7] as $p) { try { $h->g->send($p); } catch (Error $e) { echo "."; } } yield 1; })(); $h->g = $r; $r->current(); echo "\n", $v, "\n";
    unset($x, $gen, $done, $h, $r, $m, $mix);
}
"##);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r##"qqqqqqqqqqqqqqqqqqqq0
qqqqqqqqqqqqqqqqqqqq0
qqqqqqqqqqqqqqqqqqqq0
qqqqqqqqqqqqqqqqqqqq0rrrrrrrrrrrrrrrrrrrr
qqqqqqqqqqqqqqqqqqqq0
zzzzz
0
1
int(3)
int(4)
int(5)
int(6)
qqqqqqqqqqqqqqqqqqqq0
int(7)
qqqqqqqqqqqqqqqqqqqq0
int(8)
qqqqqqqqqqqqqqqqqqqq0
c ex0
int(2)
ex0
NULL
NULL
NULL
qqqqqqqqqqqqqqqqqqqq0
....
qqqqqqqqqqqqqqqqqqqq0
qqqqqqqqqqqqqqqqqqqq1
qqqqqqqqqqqqqqqqqqqq1
qqqqqqqqqqqqqqqqqqqq1
qqqqqqqqqqqqqqqqqqqq1rrrrrrrrrrrrrrrrrrrr
qqqqqqqqqqqqqqqqqqqq1
zzzzz
1
2
int(3)
int(4)
int(5)
int(6)
qqqqqqqqqqqqqqqqqqqq1
int(7)
qqqqqqqqqqqqqqqqqqqq1
int(8)
qqqqqqqqqqqqqqqqqqqq1
c ex1
int(2)
ex1
NULL
NULL
NULL
qqqqqqqqqqqqqqqqqqqq1
....
qqqqqqqqqqqqqqqqqqqq1
qqqqqqqqqqqqqqqqqqqq2
qqqqqqqqqqqqqqqqqqqq2
qqqqqqqqqqqqqqqqqqqq2
qqqqqqqqqqqqqqqqqqqq2rrrrrrrrrrrrrrrrrrrr
qqqqqqqqqqqqqqqqqqqq2
zzzzz
2
3
int(3)
int(4)
int(5)
int(6)
qqqqqqqqqqqqqqqqqqqq2
int(7)
qqqqqqqqqqqqqqqqqqqq2
int(8)
qqqqqqqqqqqqqqqqqqqq2
c ex2
int(2)
ex2
NULL
NULL
NULL
qqqqqqqqqqqqqqqqqqqq2
....
qqqqqqqqqqqqqqqqqqqq2
"##, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
