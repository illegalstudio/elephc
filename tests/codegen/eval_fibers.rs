//! Purpose:
//! End-to-end tests for `Fiber`, `var_export()` and `$this` in closures of interpreted code.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - `$argc` keeps the fragment out of the compiler.
//! - Expected texts are PHP's output for the same program; `MAIN` stands for the script path.

use crate::support::*;

/// Evaluated code constructs and drives `Fiber`: values cross each suspension, and traces,
/// `__FUNCTION__`, `$this` and `var_export()` answer as in PHP while several are suspended.
#[test]
fn test_eval_drives_fibers() {
    let out = compile_and_run(r##"<?php
define('MAIN', __FILE__);
$code = $argc > 9 ? '' : <<<'CODE'
function inner($x) { $r = Fiber::suspend($x); echo __FUNCTION__, " got $r\n"; }
function body($n) { try { inner($n); $v = Fiber::suspend("two"); throw new Exception("boom"); } finally { echo "finally $v\n"; } }
function probe() { return __FUNCTION__; }
class Box { private $v = "scoped"; function run() { return new Fiber(function () { Fiber::suspend($this->v); return get_class($this) . "|" . self::class; }); } }
$a = new Fiber('body');
echo $a->start("one"), "\n";
$b = (new Box)->run();
echo $b->start(), "|", var_export($b->isSuspended(), true), "\n";
echo probe(), "\n";
echo $a->resume("R1"), "\n";
function drive($a) { try { $a->resume("R2"); } catch (Exception $e) { echo $e->getMessage(), " ", $e->getLine(), "\n", str_replace(MAIN, "MAIN", $e->getTraceAsString()), "\n"; } }
drive($a);
var_export([$a->isTerminated(), 1.5, null]);
echo "\n";
$b->resume(); echo $b->getReturn(), "\n";
$c = new Fiber(function () { try { Fiber::suspend(1); } finally { echo "destroyed\n"; } });
$c->start(); unset($c); echo "after\n";
$d = new Fiber(function (...$all) { try { Fiber::suspend(count($all)); } catch (RuntimeException $e) { echo get_class($e), " in ", $e->getMessage(), "\n"; } Fiber::suspend(); });
echo $d->start(1, 2, 3), "\n";
$d->throw(new RuntimeException("x"));
$d->resume();
try { $d->resume(); } catch (FiberError $e) { echo $e->getMessage(), "\n"; }
var_export("q'");
echo "\n";
CODE;
eval($code);
"##);
    assert_eq!(out, r##"one
scoped|true
probe
inner got R1
two
finally R2
boom 2
#0 [internal function]: body('one')
#1 MAIN(29) : eval()'d code(11): Fiber->resume('R2')
#2 MAIN(29) : eval()'d code(12): drive(Object(Fiber))
#3 MAIN(29): eval()
#4 {main}
array (
  0 => true,
  1 => 1.5,
  2 => NULL,
)
Box|Box
destroyed
after
3
RuntimeException in x
Cannot resume a fiber that is not suspended
'q\''
"##);
}

/// A closure written where `$this` exists is bound to it, inside and outside the fragment.
#[test]
fn test_eval_closures_are_bound_to_this() {
    let out = compile_and_run(r##"<?php
function run(mixed $c) { return $c(); }
$code = $argc > 9 ? '' : <<<'CODE'
class Base { private $v = "scoped";
  function a() { return function () { return $this->v . " " . self::class . " " . static::class; }; }
  function s() { return static function () { return isset($this) ? "has" : "none"; }; }
  function nested() { $f = function () { return function () { return $this->v; }; }; return $f(); }
}
class Child extends Base {}
$f = (new Child)->a();
echo $f(), "\n", call_user_func($f), "\n", run($f), "\n";
echo ((new Child)->s())(), "\n";
echo ((new Child)->nested())(), "\n";
var_dump((new ReflectionFunction($f))->getClosureThis() instanceof Child);
class Other { private $v = "other"; }
$g = Closure::bind($f, new Other, Other::class);
try { echo $g(), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
class Holder { public $n = 0; function each() { $this->n = 0; array_map(function ($x) { $this->n += $x; }, [1, 2, 3]); return $this->n; } }
echo (new Holder)->each(), "\n";
class D { function make() { return function () {}; } function __destruct() { echo "destruct D\n"; } }
$h = (new D)->make(); echo "held\n"; unset($h); echo "end\n";
CODE;
eval($code);
"##);
    assert_eq!(out, r##"scoped Base Child
scoped Base Child
scoped Base Child
none
scoped
bool(true)
other Other Other
6
held
destruct D
end
"##);
}

/// Named arguments of `start()` reach the callable's parameters and those of `resume()` and
/// `throw()` bind PHP's parameter names, an unknown one being PHP's `Error`.
#[test]
fn test_eval_binds_named_fiber_arguments() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$f = new Fiber(function ($a, $b = "B") { $x = Fiber::suspend("$a$b"); echo "got $x\n"; try { Fiber::suspend(); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; } });
echo $f->start(b: "y", a: "x"), "\n";
$f->resume(value: 123);
$f->throw(exception: new Exception("E"));
try { $f->resume(nope: 1); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
CODE);
"##);
    assert_eq!(out, "xy\ngot 123\ncaught E\nError: Unknown named parameter $nope\n");
}

/// No argument a caller passes to `start()` is taken for the named-argument form.
#[test]
fn test_eval_fiber_start_forwards_any_positional_values() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$show = function (...$args) { echo count($args), ":", strlen($args[0] ?? ""), ":", json_encode($args[1] ?? $args), "\n"; };
$f = new Fiber($show); $f->start("\0elephc_fiber_named", [10, 20]);
try { $f->start(a: 1); } catch (FiberError $e) { echo $e->getMessage(), "\n"; }
$g = new Fiber($show); $g->start("ab", [1]);
$h = new Fiber(function ($a, $b) { echo $a, $b, "\n"; }); $h->start(b: "y", a: "x");
CODE);
"##);
    assert_eq!(out, "2:19:[10,20]\nCannot start a fiber that has already been started\n2:2:[1]\nxy\n");
}

/// Verifies a compiled Fiber allocated where an evaluated one was freed is not taken for it: its
/// `start()` refuses a name its callable lacks, and the next evaluated Fiber still reads
/// positional arguments.
#[test]
fn test_eval_fiber_wrapper_flag_does_not_outlive_its_fiber() {
    let out = compile_and_run(r##"<?php
function native(): Fiber { return new Fiber(function () { echo "native\n"; }); }
eval($argc > 9 ? '' : <<<'CODE'
for ($n = 0; $n < 2; $n++) {
    $f = new Fiber(function (int $x, int $y) { echo "$x $y\n"; });
    $f->start(y: 7, x: $n);
    unset($f);
    $g = native();
    try { $g->start(x: 1); } catch (Error $error) { echo $error->getMessage(), "\n"; }
    unset($g);
    $h = new Fiber(function (...$a) { echo count($a), "\n"; });
    $h->start([1, 2]);
    unset($h);
}
CODE);
"##);
    assert_eq!(out, "0 7\nUnknown named parameter $x\n1\n1 7\nUnknown named parameter $x\n1\n");
}

/// Named `start()` arguments on a Fiber that compiled code built bind by parameter name, for
/// closures, invokable objects, static methods and builtins, as PHP binds them.
#[test]
fn test_eval_named_start_on_a_compiled_fiber() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$k = "cap";
$f = new Fiber(function ($a, $b = 2) use ($k) { echo $a, $b, $k, " "; $v = Fiber::suspend(1); echo $v, " "; return 9; });
$g = new Fiber(function ($a = 1, ...$rest) { echo $a, json_encode($rest), " "; });
$h = new Fiber(function () {});
class P { public function __invoke($x, $y) { echo "inv$x$y "; } public static function s($x, $y) { echo "s$x$y "; } }
$i = new Fiber(new P); $s = new Fiber([P::class, "s"]); $n = new Fiber("str_pad");
eval($argc > 9 ? '' : <<<'CODE'
echo $f->start(b: 5, a: 4), " "; $f->resume("r"); echo $f->getReturn(), " ";
try { $f->start(a: 1); } catch (FiberError $e) { echo "twice "; }
$g->start(3, extra: "e".$argc);
try { $h->start(z: str_repeat("z", 30)); } catch (Error $e) { echo $e->getMessage(), " "; }
$i->start(y: 2, x: 1); $s->start(y: 4, x: 3);
$n->start(length: 4, string: "a"); echo "[", $n->getReturn(), "]";
CODE);
"#,
    );
    assert!(out.success, "{}{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "45cap 1 r 9 twice 3{\"extra\":\"e1\"} Unknown named parameter $z inv12 s34 [a   ]",
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
