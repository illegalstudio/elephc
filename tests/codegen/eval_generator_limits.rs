//! Purpose:
//! The same generator limits inside `eval()`: resuming running or finished generators, and
//! `Fiber::suspend()` / `Fiber::getCurrent()` in a generator body.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - `$argc` keeps the fragment out of the compiler.
//! - Expected texts are PHP 8.3's output for the same program.

use crate::support::*;

/// Finished and advanced generators raise in evaluated code as in PHP.
#[test]
fn test_eval_finished_and_advanced_generators_raise() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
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
CODE);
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

/// A running evaluated generator cannot be resumed.
#[test]
fn test_eval_running_generator_cannot_be_resumed() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
class H { public Generator $g; }
function t($f){ try { $f(); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function g(){ yield 1; yield 2; return 3; }
echo "-- running\n"; foreach (["next","send","throw","current","key","valid","rewind","getReturn","foreach"] as $m) { $w=new H; $gen = (function() use($w,$m) { echo "$m: "; t(function() use($w,$m){ if ($m==="send") $w->g->send(1); elseif ($m==="throw") $w->g->throw(new Exception("in")); elseif ($m==="foreach") { foreach($w->g as $v){} } elseif ($m==="next") var_dump($w->g->next()); elseif ($m==="current") var_dump($w->g->current()); elseif ($m==="key") var_dump($w->g->key()); elseif ($m==="valid") var_dump($w->g->valid()); elseif ($m==="rewind") var_dump($w->g->rewind()); else var_dump($w->g->getReturn()); }); yield 1; yield 2; })(); $w->g = $gen; $gen->current(); }
echo "-- running after second\n"; $w=new H; $gen=(function() use($w){ yield 1; t(function() use($w){ $w->g->rewind(); }); t(function() use($w){ foreach($w->g as $v){} }); yield 2; })(); $w->g=$gen; $gen->current(); $gen->next();
echo "-- yield from self\n"; $h=new H; $gen=(function() use($h){ yield 1; $s=$h->g; yield from $s; })(); $h->g=$gen; t(function() use($gen){ foreach($gen as $v) echo $v; });
CODE);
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

/// Delegation over closed evaluated generators raises.
#[test]
fn test_eval_yield_from_closed_generator_raises() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
class H { public Generator $g; }
function t($f){ try { $f(); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function g(){ yield 1; yield 2; return 3; }
echo "-- yield from finished\n"; $f=g(); foreach($f as $v){} t(function() use($f){ $o=(function() use($f){ $r = yield from $f; echo $r; })(); foreach($o as $v) echo $v; echo "\n"; });
echo "-- yield from advanced\n"; $f=g(); $f->next(); t(function() use($f){ $o=(function() use($f){ yield from $f; })(); foreach($o as $v) echo $v; echo "\n"; });
echo "-- throw escaped\n"; $e=(function(){ yield 1; throw new Exception("x"); })(); t(function() use($e){ foreach($e as $v){} }); t(function() use($e){ foreach($e as $v){} }); t(function() use($e){ var_dump($e->getReturn()); }); t(function() use($e){ $e->rewind(); });
echo "-- getReturn unfinished\n"; $q=g(); t(function() use($q){ $q->getReturn(); });
CODE);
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

/// An evaluated generator body suspends the enclosing Fiber and sees it as current.
#[test]
fn test_eval_fiber_suspend_inside_generator() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
function g(){ $x = Fiber::suspend("s1"); echo "got $x\n"; echo get_class(Fiber::getCurrent()), "\n"; yield 1; return 2; }
$f = new Fiber(function(){ $gen = g(); foreach ($gen as $v) echo "v=$v\n"; try { foreach ($gen as $v) {} } catch (Exception $e) { echo $e->getMessage(), "\n"; } try { $gen->rewind(); } catch (Exception $e) { echo $e->getMessage(), "\n"; } return $gen->getReturn(); });
$r = $f->start(); echo "r=$r\n"; $f->resume("R"); echo $f->getReturn(), "\n";
try { foreach (g() as $v) {} } catch (FiberError $e) { echo $e->getMessage(), "\n"; }
$h = null; $gen = (function() use (&$h) { try { $h->next(); } catch (Error $e) { echo $e->getMessage(), "\n"; } yield 1; })(); $h = $gen; var_dump($gen->current());
$x = g2(); function g2(){ yield 1; } try { $x->getReturn(); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$x->next(); var_dump($x->current(), $x->key()); try { foreach($x as $v){} } catch (Exception $e) { echo $e->getMessage(), "\n"; }
try { $x->throw(new Exception("boom")); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
CODE);
"##);
    assert_eq!(out, r##"r=s1
got R
Fiber
v=1
Cannot traverse an already closed generator
Cannot rewind a generator that was already run
2
Cannot suspend outside of a fiber
Cannot resume an already running generator
int(1)
Cannot get return value of a generator that hasn't returned
NULL
NULL
Cannot traverse an already closed generator
boom
"##);
}

/// `Fiber::getCurrent()` never shows the Fiber elephc drives a generator with.
#[test]
fn test_eval_fiber_get_current_skips_generator_fibers() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
var_dump(Fiber::getCurrent());
function g(){ $c = Fiber::getCurrent(); echo $c === null ? "null" : get_class($c), "\n"; yield 1; echo Fiber::getCurrent() === null ? "null" : "fiber", "\n"; }
foreach (g() as $v) {}
$f = null; $f = new Fiber(function() use (&$f) { $c = Fiber::getCurrent(); var_dump($c === $f); foreach (g() as $v) {} echo Fiber::getCurrent() === $f ? "same\n" : "other\n"; $k = new Fiber(function() { foreach (g() as $v) {} }); $k->start(); 
$outer = (function() use (&$f) { $inner = (function() use (&$f) { var_dump(Fiber::getCurrent() === $f); Fiber::suspend("deep"); var_dump(Fiber::getCurrent() === $f); yield 1; })(); yield from $inner; })(); foreach ($outer as $v) echo $v, "\n"; var_dump(call_user_func(["Fiber", "getCurrent"]) === $f); });
echo $f->start(), "\n"; $f->resume(); 
CODE);
"##);
    assert_eq!(out, r##"NULL
null
null
bool(true)
Fiber
fiber
same
Fiber
fiber
bool(true)
deep
bool(true)
1
bool(true)
"##);
}

/// Destroying a suspended evaluated generator or its Fiber unwinds as in PHP.
#[test]
fn test_eval_fiber_suspend_during_generator_destruction() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
function g(){ try { yield 1; } finally { echo "gfin before\n"; try { Fiber::suspend("in-finally"); echo "after\n"; } catch (FiberError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } } }
$f = new Fiber(function(){ $x = g(); foreach($x as $v) { break; } unset($x); echo "unset done\n"; });
$r = $f->start(); echo "r=$r\n"; if ($f->isSuspended()) $f->resume(); echo "end\n";
function h(){ try { Fiber::suspend(1); } finally { echo "h finally\n"; } yield 1; }
$f = new Fiber(function(){ try { foreach(h() as $v) {} } finally { echo "fiber finally\n"; } });
$f->start(); unset($f); echo "after unset\n";
CODE);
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

/// Iterator functions and nested delegation through evaluated generators and Fibers.
#[test]
fn test_eval_generator_limits_with_iterator_functions_and_nested_fibers() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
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
CODE);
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

/// Suspensions in evaluated generators leave nothing allocated.
#[test]
fn test_eval_generator_suspensions_release_yielded_values() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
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
CODE);
"##);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r##"ok
"##, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A standalone `{ }` block is accepted in evaluated code, in generator bodies too.
#[test]
fn test_eval_runs_standalone_blocks() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
{ echo 1; }
if (true) { { echo 2; } } {}
{ $a = 3; { function inblock() { return 4; } } }
echo $a, inblock(), "\n";
for ($i = 0; $i < 3; $i++) { { if ($i == 1) continue; if ($i == 2) { break; } } echo "i$i\n"; }
function f() { { $x = yield 1; } { yield $x; } }
$g = f(); echo $g->current(), $g->send(5), "\n";
CODE);
"##);
    assert_eq!(out, r##"1234
i0
15
"##);
}
