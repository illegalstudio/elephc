//! Purpose:
//! Regression tests for the stack an exception keeps from its creation: `getTrace()`,
//! `getTraceAsString()`, `__toString()` and the report of an uncaught exception.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5; fixtures cut the directory out of file names,
//!   and the source always starts on line 1 of `test.php`.

use super::*;

/// The text of a trace writes every kind of value, and the arguments actually passed.
#[test]
fn test_trace_text_formats_every_argument() {
    let out = compile_and_run(
        r##"<?php
namespace App;
enum Suit { case H; }
class S {
    static function mk(...$a) { return new \RuntimeException('mk'); }
    function __invoke($x) { throw new \LogicException('inv'); }
    function __call($n, $a) { throw new \LogicException($n); }
}
function sum(int $a, &$r, ?S $s = null, $f = 1.0) { throw new \LogicException('sum'); }
function show(\Throwable $t) { echo str_replace(__DIR__ . '/', '', $t->getTraceAsString()), "\n--\n"; }
$r = "a\n\t\\é long string";
try { sum(1, $r); } catch (\Exception $e) { show($e); }
try { sum(1, $r, new S, 2.0); } catch (\Exception $e) { show($e); }
show(S::mk(1, 1.0, 1e100, NAN, -0.0, null, false, Suit::H, STDIN, [1], fn() => 1, new \stdClass));
try { (new S)(3); } catch (\Exception $e) { show($e); }
try { (new S)->foo(1, 2); } catch (\Exception $e) { show($e); }
"##,
    );
    assert_eq!(
        out,
        r##"#0 test.php(12): App\sum(1, 'a\n\t\\\xC3\xA9 long str...')
#1 {main}
--
#0 test.php(13): App\sum(1, 'a\n\t\\\xC3\xA9 long str...', Object(App\S), 2.0)
#1 {main}
--
#0 test.php(14): App\S::mk(1, 1.0, 1.0E+100, NAN, -0.0, NULL, false, App\Suit::H, Resource id #1, Array, Object(Closure), Object(stdClass))
#1 {main}
--
#0 test.php(15): App\S->__invoke(3)
#1 {main}
--
#0 test.php(16): App\S->__call('foo', Array)
#1 {main}
--
"##
    );
}

/// `(string) $e` prints every previous exception, oldest first, with the stack each was created on.
#[test]
fn test_exception_text_prints_the_chain() {
    let out = compile_and_run(
        r##"<?php
class Own extends Exception { public function __toString(): string { return 'own ' . $this->getMessage(); } }
function deep(int $n) { if ($n === 0) { throw new LogicException('deep'); } deep($n - 1); }
function wrap() { try { deep(1); } catch (LogicException $e) { throw new RuntimeException('outer', 5, $e); } }
function text(Throwable $e): string { return str_replace(__DIR__ . '/', '', (string) $e); }
try { wrap(); } catch (Exception $e) { echo text($e), "\n"; }
try { throw new Own('a', 0, $e); } catch (Own $o) { echo $o, ' ', $o->getPrevious() === $e ? 'same' : 'other', "\n"; }
$made = new Exception('');
function raise($e) { throw $e; }
try { raise($made); } catch (Exception $e) { echo text($e), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"LogicException: deep in test.php:3
Stack trace:
#0 test.php(3): deep(0)
#1 test.php(4): deep(1)
#2 test.php(6): wrap()
#3 {main}

Next RuntimeException: outer in test.php:4
Stack trace:
#0 test.php(6): wrap()
#1 {main}
own a same
Exception in test.php:8
Stack trace:
#0 {main}
"##
    );
}

/// Frames show dynamic constructors, reflected calls, and the current value of a changed parameter.
#[test]
fn test_trace_frames_name_constructors_and_changed_arguments() {
    let out = compile_and_run(
        r##"<?php
class A {
    public function __construct(public int $n) { if ($n > 1) { throw new Exception('ctor'); } }
    public static function make($n) { return new static($n); }
}
function changed($x, $y) { $x = (string) $x; unset($y); throw new Exception('m' . $x); }
function walk() { yield 1; throw new Exception('gen'); }
$name = 'A';
foreach ([fn() => new $name(2), fn() => A::make(3), fn() => (new ReflectionClass('A'))->newInstance(4), fn() => changed(true, 5), function () { foreach (walk() as $v) {} }] as $i => $f) {
    try { $f(); } catch (Exception $e) {
        $frame = $e->getTrace()[0];
        echo $i, ' ', count($e->getTrace()), ' ', $frame['class'] ?? '-', $frame['type'] ?? ' ', $frame['function'], ' ', $frame['line'] ?? 'none', ' ', json_encode($frame['args']), "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        r##"0 2 A->__construct 9 [2]
1 3 A->__construct 4 [3]
2 3 A->__construct none [4]
3 2 - changed 9 ["1",null]
4 2 - walk 9 []
"##
    );
}

/// A loop condition written before the variable can become null still sees the null.
#[test]
fn test_null_checks_in_object_loops() {
    let out = compile_and_run(
        r##"<?php
class N { public ?N $next = null; public string $m = 'x'; function next(): ?N { return $this->next; } }
function a(N $e) { $c = $e; while ($c !== null) { echo $c->m; $c = $c->next(); } echo "|"; }
function b(N $e) { $c = $e; while (null !== $c) { echo $c->m; $c = $c->next; } echo "|"; }
function c(N $e) { for ($c = $e; $c !== null; $c = $c->next()) { echo $c->m; } echo $c === null ? "null\n" : "set\n"; }
$a = new N; $a->next = new N;
a($a); b($a); c($a);
"##,
    );
    assert_eq!(
        out,
        r##"xx|xx|xxnull
"##
    );
}

/// The stack of a generator continues in the code that resumed it.
#[test]
fn test_traces_cross_generators() {
    let out = compile_and_run(
        r##"<?php
ob_start(fn($s) => str_replace(__DIR__ . '/', '', $s));
function gen() { yield 1; debug_print_backtrace(); throw new Exception('gen'); }
function both() { yield from gen(); }
function direct() { foreach (gen() as $v) {} }
function nested() { foreach (both() as $v) {} }
foreach (['direct', 'nested'] as $n) { try { $n(); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; } }
"##,
    );
    assert_eq!(
        out,
        r##"#0 test.php(5): gen()
#1 test.php(7): direct()
#0 test.php(5): gen()
#1 test.php(7): direct()
#2 {main}
#0 test.php(4): gen()
#1 test.php(6): both()
#2 test.php(7): nested()
#0 test.php(4): gen()
#1 test.php(6): both()
#2 test.php(7): nested()
#3 {main}
"##
    );
}

/// A reflected call with too few arguments fails inside the function it names.
#[test]
fn test_reflected_arity_errors_start_in_the_callee() {
    let out = compile_and_run(
        r##"<?php
class T { public function two($a, $b) {} public static function one($a) {} }
function f($a) {}
foreach ([fn() => (new ReflectionMethod('T', 'two'))->invoke(new T, 1), fn() => (new ReflectionMethod('T', 'one'))->invokeArgs(null, []), fn() => (new ReflectionFunction('f'))->invoke()] as $call) {
    try { $call(); } catch (ArgumentCountError $e) {
        $frame = $e->getTrace()[0];
        echo $e->getLine(), ' ', $frame['class'] ?? '', $frame['type'] ?? '', $frame['function'], ' ', count($frame['args']), ' ', isset($frame['line']) ? 'line' : 'internal', "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        r##"2 T->two 1 internal
2 T::one 0 internal
3 f 0 internal
"##
    );
}

/// Traces die with their exceptions, whether caught, rethrown, wrapped or dropped by `finally`.
#[test]
fn test_exception_traces_do_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class My extends Exception { public $o; function __construct($m, $p = null) { $this->o = new stdClass; parent::__construct($m, 0, $p); } }
function g(array $a, $s) { $s .= 'x'; throw new My('boom', new LogicException('inner')); }
function run() {
    try { g([1, new stdClass], 'abc'); } catch (Exception $e) {
        return strlen("$e") + count($e->getTrace()) + strlen($e->getTraceAsString()) + strlen($e->getPrevious());
    }
}
$t = 0;
for ($i = 0; $i < 50; $i++) { $t += run() > 0 ? 1 : 0; }
try { try { run(); throw new Exception('q'); } finally { $k = new Error('z'); } } catch (Exception $e) { $m = $e; unset($e, $k); }
echo $t, $m->getTraceAsString(), "\n";
unset($m);
"##,
    );
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(out.stdout, "50#0 {main}\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// The report of an uncaught exception prints the stack of every exception in the chain.
#[test]
fn test_uncaught_chain_keeps_each_creation_stack() {
    let out = compile_and_run_expect_failure(
        r##"<?php
function outer($x) { try { throw new LogicException('in'); } catch (Exception $e) { raise(new RuntimeException('out', 5, $e)); } }
function raise($e) { throw $e; }
outer([1]);
"##,
    );
    let report = out.lines().map(|line| {
        // Every path ends in the fixture's own name.
        match (line.find('/'), line.rfind("test.php")) {
            (Some(from), Some(to)) if from < to => format!("{}{}", &line[..from], &line[to..]),
            _ => line.to_string(),
        }
    });
    assert_eq!(
        report.collect::<Vec<_>>().join("\n").trim(),
        r##"Fatal error: Uncaught LogicException: in in test.php:2
Stack trace:
#0 test.php(4): outer(Array)
#1 {main}

Next RuntimeException: out in test.php:2
Stack trace:
#0 test.php(4): outer(Array)
#1 {main}
  thrown in test.php on line 2"##
    );
}

/// Accessors, hooks, `__toString()`, iterators and array access are called from the line of the
/// expression that needs them, and a hook is named `$property::get`.
#[test]
fn test_frames_of_implicit_calls_name_their_line() {
    let out = compile_and_run(
        r##"<?php
class K implements ArrayAccess, Countable, IteratorAggregate {
    function __get($n) { throw new Exception('g'); }
    function __set($n, $v) { throw new Exception('s'); }
    function __isset($n) { throw new Exception('i'); }
    function __unset($n) { throw new Exception('u'); }
    function __toString(): string { throw new Exception('t'); }
    function offsetGet(mixed $o): mixed { throw new Exception('og'); }
    function offsetSet(mixed $o, mixed $v): void { throw new Exception('os'); }
    function offsetExists(mixed $o): bool { throw new Exception('oe'); }
    function offsetUnset(mixed $o): void { throw new Exception('ou'); }
    function count(): int { throw new Exception('c'); }
    function getIterator(): Iterator { throw new Exception('gi'); }
    function __clone() { throw new Exception('cl'); }
    function __invoke($a) { throw new Exception('in'); }
}
class H { public int $v { get { throw new Exception('hg'); } set { throw new Exception('hs'); } } }
function run(int $i, K $k, H $h, mixed $m) {
    $s = '';
    switch ($i) {
        case 0: echo $k->a; break;
        case 1: $k->a = 1; break;
        case 2: echo isset($k->a); break;
        case 3: unset($k->a); break;
        case 4: echo $k; break;
        case 5: $s .= $k; break;
        case 6: $s = "x" . $k; break;
        case 7: echo $k['a']; break;
        case 8: $k['a'] = 1; break;
        case 9: echo isset($k['a']); break;
        case 10: unset($k['a']); break;
        case 11: echo count($k); break;
        case 12: foreach ($k as $z) { echo 1; } break;
        case 13: $z = clone $k; break;
        case 14: $k(1); break;
        case 15: echo $h->v; break;
        case 16: $h->v = 3; break;
        case 17: echo $m->a; break;
        case 18: echo $m; break;
        case 19: echo strlen($m); break;
        case 20: echo $m['a']; break;
        case 21: $n = 'q'; echo $k->$n; break;
        case 22: echo $k?->a; break;
        case 23: echo $m == null; break;
        case 24: echo (string) $k; break;
        case 25: $k->a .= 'z'; break;
    }
}
for ($i = 0; $i < 26; $i++) {
    try { run($i, new K, new H, new K); echo "none $i\n"; }
    catch (Exception $e) { echo $i, ' ', $e->getMessage(), ' ', $e->getTrace()[0]['line'], ' ', $e->getTrace()[1]['line'] ?? '-', ' ', $e->getTrace()[0]['function'], "\n"; }
}
"##,
    );
    assert_eq!(
        out,
        r##"0 g 21 50 __get
1 s 22 50 __set
2 i 23 50 __isset
3 u 24 50 __unset
4 t 25 50 __toString
5 t 26 50 __toString
6 t 27 50 __toString
7 og 28 50 offsetGet
8 os 29 50 offsetSet
9 oe 30 50 offsetExists
10 ou 31 50 offsetUnset
11 c 32 50 count
12 gi 33 50 getIterator
13 cl 34 50 __clone
14 in 35 50 __invoke
15 hg 36 50 $v::get
16 hs 37 50 $v::set
17 g 38 50 __get
18 t 39 50 __toString
19 t 40 50 __toString
20 og 41 50 offsetGet
21 g 42 50 __get
22 g 43 50 __get
none 23
24 t 45 50 __toString
25 g 46 50 __get
"##
    );
}

/// A closure created where `$this` exists is bound to it, even when it never reads `$this`.
#[test]
fn test_closure_frames_show_the_bound_receiver() {
    let out = compile_and_run(
        r##"<?php
class Kid {
    function run() { $c = function ($z) { throw new RuntimeException('bound'); }; $c(1); }
    static function st() { $c = function () { throw new RuntimeException('static scope'); }; $c(); }
    function fixed() { $c = static function () { throw new RuntimeException('static'); }; $c(); }
    function nested() { $c = function () { $d = fn() => throw new RuntimeException('nested'); $d(); }; $c(); }
}
foreach ([fn() => (new Kid)->run(), fn() => Kid::st(), fn() => (new Kid)->fixed(), fn() => (new Kid)->nested()] as $f) {
    try { $f(); } catch (Exception $e) {
        foreach (array_slice($e->getTrace(), 0, 2) as $t) { echo $t['class'] ?? '', $t['type'] ?? '', $t['function'], ' '; }
        echo $e->getMessage(), "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        r##"Kid->{closure:Kid::run():3} Kid->run bound
Kid::{closure:Kid::st():4} Kid::st static scope
Kid::{closure:Kid::fixed():5} Kid->fixed static
Kid->{closure:{closure:Kid::nested():6}:6} Kid->{closure:Kid::nested():6} nested
"##
    );
}

/// A first-class callable made through an interface runs the method of the object it was made from.
#[test]
fn test_interface_method_first_class_callables() {
    let out = compile_and_run(
        r##"<?php
interface Named { function name(string $suffix): string; }
interface Loud extends Named { function shout(int ...$n): int; }
class Dog implements Loud {
    function __construct(private string $n) {}
    function name(string $suffix): string { return $this->n . $suffix; }
    function shout(int ...$n): int { return array_sum($n); }
    function __destruct() { echo "bye {$this->n}\n"; }
}
class Cat implements Named { function name(string $suffix): string { return "cat$suffix"; } }
function call(Named $x): string { $f = $x->name(...); return $f('!'); }
function keep(Loud $x): Closure { return $x->shout(...); }
echo call(new Dog('rex')), "\n", call(new Cat), "\n";
$k = keep(new Dog('max'));
echo $k(1, 2, 3), "\n";
echo (new ReflectionFunction($k))->getName(), "\n";
$k = null;
function depth(Throwable $t): int { $f = $t->getTrace(...); return count($f()); }
echo depth((fn() => new Exception('x'))()), "\n";
"##,
    );
    assert_eq!(out, r##"bye rex
rex!
cat!
6
shout
bye max
1
"##);
}

/// A callable made through an interface keeps its object alive exactly as long as the callable.
#[test]
fn test_interface_method_callable_object_lifetime() {
    let out = compile_and_run(
        r##"<?php
interface Loud { function shout(int $q, int ...$n): int; }
class Dog implements Loud { function __construct(public string $n) {} function shout(int $q, int ...$n): int { return $q; } function __destruct() { echo "bye {$this->n}\n"; } }
function keep(Loud $x): Closure { return $x->shout(...); }
function mk(string $n): Loud { return new Dog($n); }
for ($i = 0; $i < 3; $i++) { $k = keep(new Dog("a$i")); echo $k($i, 5), "\n"; $j = mk("b$i")->shout(...); echo $j(7), "\n"; }
$d = mk('kept'); $z = $d->shout(...); $z = null; echo "still\n"; $d = null; echo "gone\n";
$r = new ReflectionFunction($k); echo $r->getClosureThis()->n, $r->getName(), $r->getNumberOfParameters(), "\n";
unset($r, $k, $j); echo "end\n";
"##,
    );
    assert_eq!(
        out,
        r##"0
7
bye a0
1
bye b0
7
bye a1
2
bye b1
7
still
bye kept
gone
a2shout2
bye a2
bye b2
end
"##
    );
}

/// A trace that holds the object the exception is stored in does not keep the cycle alive, for
/// native exceptions, user subclasses, chains and errors the engine raises.
#[test]
fn test_cycles_through_trace_arguments_are_collected() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Box { public $error; function __construct(public string $name) {} function __destruct() { echo '~', $this->name, "\n"; } }
class Mine extends Exception { public $extra; }
function native(mixed $b) { return new Exception('x'); }
function mine(mixed $b) { return new Mine('x'); }
function chained(mixed $b) { return new RuntimeException('y', 3, native($b)); }
function engine(Box $b) { try { return intdiv(1, 0); } catch (DivisionByZeroError $e) { return $e; } }
function held(mixed $e): string { return $e->getTrace()[0]['args'][0]->name; }
function cycle(string $f): void { $box = new Box($f); $box->error = $f($box); }
foreach (['native', 'mine', 'chained', 'engine'] as $f) { cycle($f); gc_collect_cycles(); echo $f, "\n"; }
function survivor() { $box = new Box('held'); $box->error = native($box); return $box->error; }
$e = survivor(); gc_collect_cycles(); echo held($e), "\n";
unset($e); gc_collect_cycles(); echo "released\n";
$keep = chained(new Box('keep')); gc_collect_cycles(); echo held($keep), held($keep->getPrevious()), "\n";
function many(int $n): void { for ($i = 0; $i < $n; $i++) { $b = new stdClass; $b->e = native($b); $b->p = chained($b); } }
many(50); gc_collect_cycles(); unset($keep); echo "end\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"~native
native
~mine
mine
~chained
chained
~engine
engine
held
~held
released
keepkeep
~keep
end
"##
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Functions, methods and closures of an included file are listed like the entry script's, and
/// each frame names the file its call is written in.
#[test]
fn test_trace_frames_name_the_included_file() {
    let library = r##"<?php
namespace Lib;
function inner(int $n) { return new \LogicException("n$n"); }
function outer(callable $f) {
    return $f(2);
}
class K {
    static function go($n) { return inner($n); }
    function __toString(): string {
        return self::go(3)->getTraceAsString(); }
}
$make = fn() => inner(4);
function show_stack() {
    debug_print_backtrace(); }
"##;
    let main = r##"<?php
require __DIR__ . '/lib/library.php';
function show(string $text) { echo str_replace(__DIR__ . '/', '', $text), "\n--\n"; }
show(Lib\inner(1)->getTraceAsString());
show(Lib\outer(function ($n) {
    return Lib\inner($n);
})->getTraceAsString());
show((string) new Lib\K);
$frame = $make()->getTrace()[1];
show($frame['function'] . ' ' . $frame['file'] . ':' . $frame['line']);
ob_start();
Lib\show_stack();
show(ob_get_clean());
function strict(int $n) { throw new LogicException('strict'); }
try { Lib\outer('strict'); } catch (LogicException $e) { show($e->getTraceAsString()); }
"##;
    let out = compile_and_run_files(&[("test.php", main), ("lib/library.php", library)], "test.php");
    assert_eq!(
        out,
        r##"#0 test.php(4): Lib\inner(1)
#1 {main}
--
#0 test.php(6): Lib\inner(2)
#1 lib/library.php(5): {closure:test.php:5}(2)
#2 test.php(5): Lib\outer(Object(Closure))
#3 {main}
--
#0 lib/library.php(8): Lib\inner(3)
#1 lib/library.php(10): Lib\K::go(3)
#2 test.php(8): Lib\K->__toString()
#3 {main}
--
{closure:lib/library.php:12} test.php:9
--
#0 test.php(12): Lib\show_stack()

--
#0 lib/library.php(5): strict(2)
#1 test.php(15): Lib\outer('strict')
#2 {main}
--
"##
    );
}
