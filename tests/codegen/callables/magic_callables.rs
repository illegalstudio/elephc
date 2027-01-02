//! Purpose:
//! End-to-end tests for callables that `__call()` and `__callStatic()` answer, for static methods
//! selected through a run-time object, and for the
//! names and arguments such calls report.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is the one PHP 8.5 prints for the same program.

use crate::support::*;

/// A callable `__call()` or `__callStatic()` answers reflects as the method it was asked for.
#[test]
fn test_magic_callables_report_the_method_they_answer() {
    let out = compile_and_run(
        r##"<?php
class A {
    #[Deprecated] public function __call(string $n, array $a) { return static::class . "->$n(" . json_encode($a) . ")"; }
    public static function __callStatic(string $n, array $a) { return static::class . "::$n(" . json_encode($a) . ")"; }
    private function hidden() { return 'hidden'; }
}
class B extends A {}
function show($c) {
    $r = new ReflectionFunction($c);
    echo $r->getName(), ' ', $r->getNumberOfParameters(), ' ', $r->getNumberOfRequiredParameters(), ' ',
        $r->isVariadic() ? 'v' : '-', $r->isStatic() ? 's' : '-', $r->isInternal() ? 'i' : 'u', $r->isDeprecated() ? 'd' : '-', ' ',
        count($r->getAttributes()), ' ', $r->getClosureScopeClass()?->name, ' ', $r->getClosureCalledClass()?->name, ' ',
        get_debug_type($r->getClosureThis()), "\n";
    foreach ($r->getParameters() as $p) { echo '  ', $p, "\n"; }
    echo $r;
}
$b = new B;
foreach (['x' => $b->foo(...), 'y' => B::bar(...), 'h' => $b->hidden(...)] as $c) { show($c); echo @$c(1, 'two'), ' ', @$c(k: 3), ' ', @$c(...[1, 'z' => 2]), "\n"; }
$d = Closure::fromCallable([$b, 'dyn']); show($d); echo @$d(5), "\n";
$d = Closure::fromCallable(['B', 'sta']); show($d); echo $d(6), "\n";
$d = Closure::fromCallable('B::str'); echo $d(7), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"foo 1 0 v-id 1 A B B
  Parameter #0 [ <optional> mixed ...$arguments ]
Closure [ <internal, deprecated> public method foo ] {

  - Parameters [1] {
    Parameter #0 [ <optional> mixed ...$arguments ]
  }
}
B->foo([1,"two"]) B->foo({"k":3}) B->foo({"0":1,"z":2})
bar 1 0 vsi- 0 A B null
  Parameter #0 [ <optional> mixed ...$arguments ]
Closure [ <internal> static public method bar ] {

  - Parameters [1] {
    Parameter #0 [ <optional> mixed ...$arguments ]
  }
}
B::bar([1,"two"]) B::bar({"k":3}) B::bar({"0":1,"z":2})
hidden 1 0 v-id 1 A B B
  Parameter #0 [ <optional> mixed ...$arguments ]
Closure [ <internal, deprecated> public method hidden ] {

  - Parameters [1] {
    Parameter #0 [ <optional> mixed ...$arguments ]
  }
}
B->hidden([1,"two"]) B->hidden({"k":3}) B->hidden({"0":1,"z":2})
dyn 0 0 --id 1 A B B
Closure [ <internal, deprecated> public method dyn ] {
}
B->dyn([5])
sta 0 0 -si- 0 A B null
Closure [ <internal> static public method sta ] {
}
B::sta([6])
B::str([7])
"##
    );
}

/// A callable whose method is known only at run time reaches `__call()` or `__callStatic()`.
#[test]
fn test_undeclared_method_callables_reach_the_magic_method() {
    let out = compile_and_run(
        r##"<?php
class A {
    public function __call(string $n, array $a) { return static::class . "->$n(" . json_encode($a) . ")"; }
    public static function __callStatic(string $n, array $a) { return static::class . "::$n(" . json_encode($a) . ")"; }
}
class B extends A { public function real(int $q) { return $q; } }
$n = $argc > 0 ? 'dyn' : 'x';
var_dump(is_callable([new B, $n]), is_callable(['B', $n]), is_callable("B::$n"));
echo call_user_func([new B, $n], 1), call_user_func(['B', $n], 1), call_user_func("B::$n", 2), "\n";
echo implode(',', array_map([new B, $n], [1, 2])), "\n";
$k = [new B, $n]; echo $k(4), "\n";
$k = ['B', $n]; echo $k(4), "\n";
try { $c = Closure::fromCallable([new B, $n]); echo $c(1), "\n"; } catch (Throwable $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"bool(true)
bool(true)
bool(true)
B->dyn([1])B::dyn([1])B::dyn([2])
B->dyn([1]),B->dyn([2])
B->dyn([4])
B::dyn([4])
B->dyn([1])
"##
    );
}

/// `static::class` names the class a run-time static call selected.
#[test]
fn test_static_class_through_run_time_class_name() {
    let out = compile_and_run(
        r##"<?php
class S { static function w() { return static::class; } }
class S2 extends S {}
function f(string $class, string $m) { return $class::w() . '/' . $class::$m(); }
echo f($argc > 0 ? 'S2' : '', 'w'), ' ', f('S', 'w'), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"S2/S2 S/S
"##
    );
}

/// Exception and printed traces show the value a parameter holds, not the one it arrived with.
#[test]
fn test_trace_arguments_show_current_values() {
    let out = compile_and_run(
        r##"<?php
function thrown($a) { $a = 5; throw new Exception('t'); }
function printed($a, string $b) { $a = $a . 'q'; $b = 'new'; debug_print_backtrace(); }
function emptied(array $a) { $a = 'was an array'; throw new Exception('t'); }
function shown(Throwable $e) { $line = strtok($e->getTraceAsString(), "\n"); return substr($line, strrpos($line, ': ') + 2); }
foreach ([fn() => thrown(1), fn() => emptied([1])] as $call) {
    try { $call(); } catch (Exception $e) { echo shown($e), ' ', json_encode($e->getTrace()[0]['args']), "\n"; }
}
ob_start(); printed(1, 'old'); $line = ob_get_clean(); echo substr(strtok($line, "\n"), strrpos(strtok($line, "\n"), ': ') + 2), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"thrown(5) [5]
emptied('was an array') ["was an array"]
printed('1q', 'new')
"##
    );
}

/// The callable of a method the compiler implements inline reflects as that method.
#[test]
fn test_inline_method_callable_reflects_its_method() {
    let out = compile_and_run(
        r##"<?php
$e = new Exception('message');
$f = new ReflectionFunction($e->getMessage(...));
echo $f->getName(), ' ', $f->getClosureScopeClass()->name, ' ', get_debug_type($f->getClosureThis()), ' ', $f->invoke(), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"getMessage Exception Exception message
"##
    );
}

/// A static method is called through an object whose class is known only at run time.
#[test]
fn test_static_method_through_run_time_object() {
    let out = compile_and_run(
        r##"<?php
class A { public static function s(int $a, string ...$r) { return static::class . ":$a:" . count($r); } public function i() { return 'i'; } private static function p() { return 'p'; } }
class B extends A {}
class C { public function s($a) { return "C$a"; } }
function f(mixed $o) { return $o->s(3, 'x'); }
function g($o, $m) { return $o->$m(4); }
echo f(new B), ' ', f(new C), ' ', g(new B, 's'), "\n";
class D { static function only() { return static::class; } } class E2 extends D {}
function h(mixed $o) { return $o->only(); } echo h(new E2), "\n";
function k(object $o) { return $o->only(); } echo k(new D), "\n";
$r = [new E2, new D]; foreach ($r as $x) { echo $x->only(), ' '; $n = 'only'; echo $x->$n(), "\n"; }
try { h(new C); } catch (Error $e) { echo $e->getMessage(), "\n"; }
function w($o) { return $o::s(5); } echo w(new B), ' ', call_user_func([$argc > 0 ? new B : null, 's'], 6), "\n";
function each_static(mixed $o, int $n) { for ($i = 0; $i < $n; $i++) { $last = $o->s($i, 'r' . $i); } return $last; } echo each_static(new B, 3), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"B:3:1 C3 B:4:0
E2
D
E2 E2
D D
Call to undefined method C::only()
B:5:0 B:6:0
B:2:1
"##
    );
}

/// A trace through such a callable lists the magic method and no compiler helper.
#[test]
fn test_magic_callable_trace_hides_the_helper() {
    let out = compile_and_run(
        r##"<?php
class A {
    public function __call(string $n, array $a) { throw new Exception($n); }
    public static function __callStatic(string $n, array $a) { throw new Exception($n); }
}
$name = $argc > 0 ? 'late' : '';
$open = (new A)->early(...);
foreach ([$open, A::fixed(...), [new A, $name], ['A', $name]] as $callable) {
    try {
        call_user_func($callable, 1);
    } catch (Exception $e) {
        $frame = $e->getTrace()[0];
        echo $e->getMessage(), ' ', $frame['class'], $frame['type'], $frame['function'], ' ',
            str_contains($e->getTraceAsString(), 'elephc_magic') ? 'leaks' : 'clean', "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        "early A->__call clean\nfixed A::__callStatic clean\nlate A->__call clean\nlate A::__callStatic clean\n"
    );
}

/// `__callStatic()` does not answer for an instance method the calling class can access.
#[test]
fn test_call_static_does_not_answer_for_instance_methods() {
    let out = compile_and_run(
        r##"<?php
class A {
    public function real() { return 'real'; }
    private function hidden() { return 'hidden'; }
    protected function shared() { return 'shared'; }
    public static function open() { return 'open'; }
    public static function __callStatic($n, $a) { return "magic:$n"; }
    static function inside($n) {
        echo $n, ' ', is_callable(['A', $n]) ? 'yes' : 'no', is_callable("B::$n") ? ' yes ' : ' no ', make(['A', $n]), ' ';
        try { echo (Closure::fromCallable(['A', $n]))(), "\n"; } catch (TypeError) { echo "TypeError\n"; }
    }
}
class B extends A { function own() {} }
abstract class C { abstract function later(); static function __callStatic($n, $a) { return "magic:$n"; } }
function make($c) { try { return (Closure::fromCallable($c))(); } catch (TypeError) { return 'TypeError'; } }
function take(callable $c) { return call_user_func($c); }
$names = $argc > 0 ? ['real', 'REAL', 'hidden', 'shared', 'open', 'own', 'later', 'other'] : [];
foreach (['A', '\B', 'C'] as $class) {
    foreach ($names as $n) {
        echo $class, '::', $n, is_callable([$class, $n]) ? ' yes' : ' no', is_callable("$class::$n") ? ' yes ' : ' no ',
            make([$class, $n]), ' ', make("$class::$n"), ' ';
        try { echo take([$class, $n]), "\n"; } catch (TypeError) { echo "TypeError\n"; }
    }
}
foreach ($names as $n) { A::inside($n); }
var_dump(is_callable(['A', 'real']), is_callable('A::real'), is_callable(['A', 'other']), is_callable('A::other'));
"##,
    );
    assert_eq!(
        out,
        r##"A::real no no TypeError TypeError TypeError
A::REAL no no TypeError TypeError TypeError
A::hidden yes yes magic:hidden magic:hidden magic:hidden
A::shared yes yes magic:shared magic:shared magic:shared
A::open yes yes open open open
A::own yes yes magic:own magic:own magic:own
A::later yes yes magic:later magic:later magic:later
A::other yes yes magic:other magic:other magic:other
\B::real no no TypeError TypeError TypeError
\B::REAL no no TypeError TypeError TypeError
\B::hidden yes yes magic:hidden magic:hidden magic:hidden
\B::shared yes yes magic:shared magic:shared magic:shared
\B::open yes yes open open open
\B::own no no TypeError TypeError TypeError
\B::later yes yes magic:later magic:later magic:later
\B::other yes yes magic:other magic:other magic:other
C::real yes yes magic:real magic:real magic:real
C::REAL yes yes magic:REAL magic:REAL magic:REAL
C::hidden yes yes magic:hidden magic:hidden magic:hidden
C::shared yes yes magic:shared magic:shared magic:shared
C::open yes yes magic:open magic:open magic:open
C::own yes yes magic:own magic:own magic:own
C::later no no TypeError TypeError TypeError
C::other yes yes magic:other magic:other magic:other
real no no TypeError TypeError
REAL no no TypeError TypeError
hidden no no magic:hidden TypeError
shared no no magic:shared TypeError
open yes yes open open
own yes no magic:own magic:own
later yes yes magic:later magic:later
other yes yes magic:other magic:other
bool(false)
bool(false)
bool(true)
bool(true)
"##
    );
}
