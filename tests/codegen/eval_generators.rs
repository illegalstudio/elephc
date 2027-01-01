//! Purpose:
//! End-to-end tests for generators declared in interpreted code, and for compiled generators
//! it consumes.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - `$argc` keeps the fragment out of the compiler.
//! - Expected texts are PHP's output for the same program.

use crate::support::*;

/// `yield`, `send()`, `throw()`, `yield from`, keys, returns, `finally` and methods behave as in
/// PHP for generator functions, methods and closures declared in evaluated code.
#[test]
fn test_eval_runs_generators() {
    let out = compile_and_run(r##"<?php
$code = $argc > 9 ? '' : <<<'CODE'
function count_to(int $n) { echo "start\n"; for ($i = 1; $i <= $n; $i++) { $got = yield $i; if ($got !== null) echo "got $got\n"; } return "done"; }
$g = count_to(3);
echo get_class($g), " ", var_export($g instanceof Traversable, true), " ", var_export(is_iterable($g), true), "\n";
echo "before\n";
foreach ($g as $k => $v) echo "$k=$v\n";
echo $g->getReturn(), "\n";
$g = count_to(3);
echo $g->current(), "\n";
echo $g->send("A"), "\n";
$g->next();
echo $g->key(), ":", $g->current(), " ", var_export($g->valid(), true), "\n";
function keyed() { yield "a" => 1; yield 2; yield 10 => 3; yield 4; }
foreach (keyed() as $k => $v) echo "$k=$v;"; echo "\n";
function inner() { $x = yield 1; echo "inner got $x\n"; yield 2; return 3; }
function outer() { $r = yield from inner(); yield from [7, 8]; yield $r; }
$o = outer(); foreach ($o as $k => $v) { echo "$k=$v;"; if ($v === 1) $o->send("S"); } echo "\n";
function thrower() { try { while (true) { try { yield 1; } catch (InvalidArgumentException $e) { echo "caught ", $e->getMessage(), "\n"; } } } finally { echo "finally\n"; } }
$t = thrower(); $t->current(); $t->throw(new InvalidArgumentException("oops"));
try { $t->throw(new RuntimeException("out")); } catch (RuntimeException $e) { echo $e->getMessage(), " ", $e->getLine(), " ", var_export($t->valid(), true), "\n"; }
$t = thrower(); $t->current(); unset($t); echo "after unset\n";
try { $g = count_to("x"); } catch (TypeError $e) { echo get_class($e), "\n"; }
class Repo { private $items = ['x' => 1, 'y' => 2]; public $tag = "T";
  public function each() { foreach ($this->items as $k => $v) yield $k => $v . $this->tag . static::class . __FUNCTION__; }
  public static function make() { yield static::class; } }
class Sub extends Repo {}
foreach ((new Sub)->each() as $k => $v) echo "$k:$v;"; echo "\n";
foreach (Sub::make() as $v) echo $v, "\n";
$base = 10;
$gen = (function () use ($base) { yield $base; yield func_num_args(); })(1, 2);
foreach ($gen as $v) echo $v, ";"; echo "\n";
$arrow = fn($x) => yield $x * 2;
foreach ($arrow(21) as $v) echo $v, "\n";
class Coll implements IteratorAggregate { function getIterator(): Iterator { return new ArrayIterator(['q' => 1]); } }
function deleg() { yield from new Coll; yield from new ArrayIterator([5]); }
foreach (deleg() as $k => $v) echo "$k=$v;"; echo "\n";
function early() { if (true) return; yield; }
var_dump(iterator_to_array(early()));
echo implode(",", iterator_to_array(count_to(2), false)), "\n";
CODE;
eval($code);
"##);
    assert_eq!(out, r##"Generator true true
before
start
0=1
1=2
2=3
done
start
1
got A
2
2:3 true
a=1;0=2;10=3;11=4;
0=1;inner got S
0=7;1=8;0=3;
caught oops
finally
out 19 false
finally
after unset
TypeError
x:1TSubeach;y:2TSubeach;
Sub
10;2;
42
q=1;0=5;
array(0) {
}
start
1,2
"##);
}

/// Statics, arguments, reflection and interfaces of an evaluated generator, which compiled code
/// can also iterate.
#[test]
fn test_eval_generators_reach_compiled_code() {
    let out = compile_and_run(r##"<?php
$code = $argc > 9 ? '' : <<<'CODE'
function counter() { static $c = 0; $c++; yield $c; }
foreach (counter() as $v) echo $v; foreach (counter() as $v) echo $v; echo "\n";
function args() { yield func_get_args(); }
foreach (args(1, 2) as $v) echo implode(",", $v), "\n";
function byref(array &$a) { yield count($a); $a[] = 9; yield count($a); }
$arr = [1]; foreach (byref($arr) as $v) echo $v; echo " ", count($arr), "\n";
class Tree { function __construct(private array $n) {} function walk() { foreach ($this->n as $x) { if (is_array($x)) yield from (new Tree($x))->walk(); else yield $x; } } }
foreach ((new Tree([1, [2, [3, 4]], 5]))->walk() as $v) echo $v; echo "\n";
function fin() { try { yield 1; yield 2; } finally { echo "fin "; } }
foreach (fin() as $v) { echo $v, " "; break; } echo "after\n";
function gene(): iterable { yield 1; }
var_dump(gene() instanceof Generator, gene() instanceof Iterator);
function boom() { yield 1; throw new LogicException("x"); }
try { foreach (boom() as $v) echo $v; } catch (LogicException $e) { echo get_class($e), " ", $e->getLine(), "\n"; }
var_dump((new ReflectionFunction('boom'))->isGenerator());
function make() { return yield 5; }
$m = make(); $m->current(); $m->send(10); var_dump($m->getReturn());
return gene();
CODE;
$g = eval($code);
foreach ($g as $k => $v) echo "compiled $k $v\n";
"##);
    assert_eq!(out, r##"12
1,2
12 2
12345
1 fin after
bool(true)
bool(true)
1LogicException 13
bool(true)
int(10)
compiled 0 1
"##);
}

/// Evaluated code iterates and steps a generator of the compiled program.
#[test]
fn test_eval_consumes_compiled_generators() {
    let out = compile_and_run(r##"<?php
function gen() { yield 1; yield 2; }
$g = gen();
$h = gen();
$code = $argc > 9 ? '' : 'foreach ($g as $v) echo $v; echo " "; echo $h->current(); $h->next(); echo $h->current();';
eval($code);
"##);
    assert_eq!(out, r##"12 12"##);
}

/// A generator declared under `strict_types` gives each caller back its own mode at every
/// `yield` and at its end, while its body stays strict.
#[test]
fn test_eval_generator_keeps_strict_types_to_its_body() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
declare(strict_types=1);
function body() {
    yield 1;
    try { strlen(5); } catch (TypeError $e) { echo "body strict;"; }
    yield 2;
    try { strlen(5); } catch (TypeError $e) { echo "still strict;"; }
}
CODE);
eval($argc > 9 ? '' : <<<'CODE'
function weak(int $x) { echo $x, ";"; }
foreach (body() as $v) { weak("5"); }
weak("6");
$g = body();
$g->current(); weak("7");
$g->next(); weak("8");
$g->next(); weak("9");
CODE);
"#,
    );
    assert_eq!(
        out,
        "5;body strict;5;still strict;6;7;body strict;8;still strict;9;",
    );
}
