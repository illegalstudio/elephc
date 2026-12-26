//! Purpose:
//! Runtime regressions for unpacking an array into a function, method or constructor that
//! declares fixed parameters and a by-value variadic, when only the run time knows its keys.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - A parameter declared `array` is a boxed cell, so the call binds each element while it
//!   iterates. Such calls failed to compile, or passed the whole array as the first argument.
//! - Every fixture runs under heap debug: the collected arguments are owned by the caller until
//!   the call, also when a check in between throws.
//! - Expected output was produced by the PHP interpreter.

use crate::support::*;

/// Compiles `source` under heap debug and checks its output and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A boxed array fills the fixed parameters and then the variadic of every kind of callee.
#[test]
fn test_runtime_unpack_fills_fixed_parameters_then_the_variadic() {
    assert_clean_output(
        r#"<?php
interface T { public function f(int $x, int ...$rest): int; }
class W implements T {
    public function f(int $x, int ...$rest): int { return $x * 10 + count($rest); }
    public static function s(int $x, int ...$rest): int { return $x * 10 + count($rest); }
}
class P {
    public int $sum;
    public function __construct(int $x, int ...$rest) { $this->sum = $x * 10 + array_sum($rest); }
    public static function make(array $a): static { return new static(...$a); }
}
class Q extends P {}
function ff(int $x, int ...$rest): int { return $x * 10 + count($rest); }
function a(array $a) { return ff(...$a); }
function b(array $a) { return W::s(...$a); }
function c(W $w, array $a) { return $w->f(...$a); }
function d(T $t, array $a) { return $t->f(...$a); }
function e(array $a) { return (new P(...$a))->sum; }
echo a([4, 5, 6]), b([4, 5]), c(new W, [1]), d(new W, [2, 3]), "\n";
echo e([4, 5, 6]), '|', e([7]), '|', Q::make([1, 2, 3])->sum, get_class(Q::make([1])), "\n";
"#,
        r#"42411021
51|70|15Q
"#,
    );
}

/// Names that match no parameter follow the positional arguments; a repeated name is refused.
#[test]
fn test_runtime_unpack_collects_string_keys() {
    assert_clean_output(
        r#"<?php
interface T { public function m(int $a, int ...$r): string; }
class C implements T {
    public function __construct(int $a, int ...$r) { echo 'new ', $a, json_encode($r), ' '; }
    public function m(int $a, int ...$r): string { return $a . json_encode($r); }
    public static function s(int $a, int ...$r): string { return $a . json_encode($r); }
}
function f(int $a, int ...$r): string { return $a . json_encode($r); }
function pass(int $a, int ...$r): string { return f($a, ...$r); }
function untyped($a, ...$r): string { return $a . json_encode($r); }
function every(T $t, C $c, array $a): void {
    echo f(...$a), ' ', C::s(...$a), ' ', $c->m(...$a), ' ', $t->m(...$a), ' ', pass(...$a), ' ', untyped(...$a), ' ';
    new C(...$a);
    echo "\n";
}
function tryCall(callable $call, array $a): void {
    try { echo $call($a), "\n"; } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
$c = new C(0);
every($c, $c, [1, 2, 'k' => 3, 'j' => 4]);
every($c, $c, ['a' => 1, 'k' => 3]);
every($c, $c, ['k' => 3, 'a' => 1, 'r' => 9]);
every($c, $c, [7]);
tryCall(fn (array $a) => f(...$a, ...[4, 5]), [1, 'q' => 2]);
tryCall(fn (array $a) => f(...$a, ...$a), ['q' => 2, 'a' => 1]);
tryCall(fn (array $a) => f(...$a, w: 3), [1, 'q' => 2]);
tryCall(fn (array $a) => f(...$a, q: 3), [1, 'q' => 2]);
tryCall(fn (array $a) => f(9, 8, ...$a), [1, 'q' => 2]);
tryCall(fn (array $a) => f(...$a), [1, 'a' => 2]);
tryCall(fn (array $a) => f(...$a), ['a' => 1, 'k' => 2, 3 => 5]);
echo f(1, 2, k: 3), f(1), C::s(4, 5, k: 6), call_user_func('f', 1, 2), "\n";
"#,
        r#"new 0[] 1{"0":2,"k":3,"j":4} 1{"0":2,"k":3,"j":4} 1{"0":2,"k":3,"j":4} 1{"0":2,"k":3,"j":4} 1{"0":2,"k":3,"j":4} 1{"0":2,"k":3,"j":4} new 1{"0":2,"k":3,"j":4} 
1{"k":3} 1{"k":3} 1{"k":3} 1{"k":3} 1{"k":3} 1{"k":3} new 1{"k":3} 
1{"k":3,"r":9} 1{"k":3,"r":9} 1{"k":3,"r":9} 1{"k":3,"r":9} 1{"k":3,"r":9} 1{"k":3,"r":9} new 1{"k":3,"r":9} 
7[] 7[] 7[] 7[] 7[] 7[] new 7[] 
1{"0":4,"1":5,"q":2}
Error: Named parameter $q overwrites previous argument
1{"q":2,"w":3}
Error: Named parameter $q overwrites previous argument
9{"0":8,"1":1,"q":2}
Error: Named parameter $a overwrites previous argument
Error: Cannot use positional argument after named argument during unpacking
1{"0":2,"k":3}1[]4{"0":5,"k":6}1[2]
"#,
    );
}

/// A missing fixed parameter raises PHP's `ArgumentCountError`, which extra names never prevent.
#[test]
fn test_runtime_unpack_reports_missing_arguments() {
    assert_clean_output(
        r#"<?php
class C {
    public function __construct(int $a, int $b, int ...$r) {}
    public function m(int $a, int ...$r) {}
    public static function s(int $a, int ...$r) {}
}
function f(int $a, int ...$r) { return $a; }
function opt(int $a, int $b = 7, int ...$r) { return "$a $b " . json_encode($r); }
function message(callable $call, array $a): void {
    try {
        echo $call($a), "\n";
    } catch (ArgumentCountError $e) {
        echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n";
    }
}
message(fn (array $a) => f(...$a), []);
message(fn (array $a) => f(...$a), ['k' => 5]);
message(fn (array $a) => C::s(...$a), []);
message(fn (array $a) => (new C(1, 2))->m(...$a), []);
message(fn (array $a) => new C(...$a), [1]);
message(fn (array $a) => new C(...$a), ['b' => 1, 'k' => 2]);
message(fn (array $a) => opt(...$a), ['b' => 1, 'k' => 2]);
message(fn (array $a) => opt(...$a), ['a' => 1, 'k' => 2]);
message(fn (array $a) => opt(...$a), [1, 2, 3]);
"#,
        r#"Too few arguments to function f(), 0 passed in FILE on line 16 and exactly 1 expected
Too few arguments to function f(), 0 passed in FILE on line 17 and exactly 1 expected
Too few arguments to function C::s(), 0 passed in FILE on line 18 and exactly 1 expected
Too few arguments to function C::m(), 0 passed in FILE on line 19 and exactly 1 expected
Too few arguments to function C::__construct(), 1 passed in FILE on line 20 and exactly 2 expected
C::__construct(): Argument #1 ($a) not passed
opt(): Argument #1 ($a) not passed
1 7 {"k":2}
1 2 [3]
"#,
    );
}

/// Each element is converted to, or refused by, the variadic's declared type after the fixed
/// parameters are checked. The error names the implementation the receiver selects.
#[test]
fn test_runtime_unpack_checks_the_element_type() {
    assert_clean_output(
        r#"<?php
class S { public function __toString(): string { return 'S'; } }
interface T { public function m(int $a, int ...$r): string; }
class C implements T {
    public function __construct(int $a = 0, S ...$r) {}
    public function m(int $a, int ...$r): string { return 'C' . json_encode($r); }
    public static function s(int $a, ?int ...$r): string { return json_encode($r); }
}
class Wide implements T { public function m(int $a, int|string ...$r): string { return 'Wide' . json_encode($r); } }
class Child extends C {}
function f(int $a, int ...$r): string { return json_encode($r); }
function strings(string ...$r): string { return json_encode($r); }
function floats(int $a, float ...$r): string { return json_encode(array_map('is_float', $r)); }
function lists(int $a, array ...$r): string { return json_encode($r); }
function message(callable $call, array $a): void {
    try {
        echo $call($a), "\n";
    } catch (TypeError $e) {
        echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n";
    }
}
function made(array $a): string { new C(...$a); return 'made'; }
message(fn (array $a) => f(...$a), [1, 2, 'b']);
message(fn (array $a) => f(...$a), [1, 2, 'k' => 'b']);
message(fn (array $a) => f(...$a), ['x', 'y']);
message(fn (array $a) => f(...$a), [1, null]);
message(fn (array $a) => f(...$a), [1, '2', 3.0, true]);
message(fn (array $a) => C::s(...$a), [1, null, 2]);
message(fn (array $a) => C::s(...$a), [1, 'zz']);
message(fn (array $a) => made($a), [1, new S, 2]);
message(fn (array $a) => made($a), [1, new S]);
message(fn (array $a) => strings(...$a), [1, new S, 2.5]);
message(fn (array $a) => strings(...$a), [1, []]);
message(fn (array $a) => floats(...$a), [1, 2, 'k' => '3']);
message(fn (array $a) => lists(...$a), [1, [2], 'k' => ['a' => 3]]);
message(fn (array $a) => lists(...$a), [1, [2], 5]);
foreach ([new C, new Wide, new Child] as $t) {
    message(fn (array $a) => $t->m(...$a), [1, 2, 'k' => 'b']);
}
"#,
        r#"f(): Argument #3 must be of type int, string given, called in FILE on line 23
f(): Argument #3 must be of type int, string given, called in FILE on line 24
f(): Argument #1 ($a) must be of type int, string given, called in FILE on line 25
f(): Argument #2 must be of type int, null given, called in FILE on line 26
[2,3,1]
[null,2]
C::s(): Argument #2 must be of type ?int, string given, called in FILE on line 29
C::__construct(): Argument #3 must be of type S, int given, called in FILE on line 22
made
["1","S","2.5"]
strings(): Argument #2 must be of type string, array given, called in FILE on line 33
{"0":true,"k":true}
{"0":[2],"k":{"a":3}}
lists(): Argument #3 must be of type array, int given, called in FILE on line 36
C::m(): Argument #3 must be of type int, string given, called in FILE on line 38
Wide{"0":2,"k":"b"}
C::m(): Argument #3 must be of type int, string given, called in FILE on line 38
"#,
    );
}

/// An override, a late-bound static method and an anonymous class check the elements their own
/// declaration accepts.
#[test]
fn test_runtime_unpack_binds_the_selected_implementation() {
    assert_clean_output(
        r#"<?php
interface T { public function f(int $x, int ...$rest): string; }
class A implements T { public function f(int $x, int ...$rest): string { return "A" . $x . json_encode($rest); } }
class B implements T { public function f(int $x, int|string ...$rest): string { return "B" . $x . json_encode($rest); } }
class B2 extends A { }
class D extends A { public function f(int $x, ?int ...$rest): string { return "D" . parent::f($x, ...array_filter($rest)); } }
abstract class L { static function mk(array $a) { return static::q(...$a); } static function q(int $x, int ...$r) { return static::class . $x . json_encode($r); }
  static function n(array $a) { return new static(...$a); } public array $v; function __construct(int $x, int ...$r) { $this->v = $r; } 
  static function me(array $a) { return self::q(...$a); } }
class L1 extends L {} class L2 extends L { static function q(int $x, int ...$r) { return "over" . parent::q($x, ...$r); } }
function g(T $t, array $a) { try { echo $t->f(...$a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n"; } }
function h(?A $t, array $a) { try { echo $t?->f(...$a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n"; } }
foreach ([new A, new B, new B2, new D, new class implements T { public function f(int $x, int ...$rest): string { return "anon" . $x . json_encode($rest); } }] as $o) {
  g($o, [1, 2, 'k' => 3]); g($o, [1, 2, 'k' => "s"]); g($o, [1, null]);
}
h(new A, [1, 2]); h(null, [1, 2]); h(new D, [1, 'q' => 'z']);
foreach ([[1, 2, 'k' => 3], [1, 'zz']] as $a) { foreach ([L1::class, L2::class] as $c) {
 try { echo $c === 'L1' ? L1::mk($a) : L2::mk($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n"; }
 try { echo $c === 'L1' ? L1::me($a) : L2::me($a), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n"; }
 try { echo json_encode(($c === 'L1' ? L1::n($a) : L2::n($a))->v), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n"; }
}}
"#,
        r#"A1{"0":2,"k":3}
A::f(): Argument #3 must be of type int, string given, called in FILE on line 11
A::f(): Argument #2 must be of type int, null given, called in FILE on line 11
B1{"0":2,"k":3}
B1{"0":2,"k":"s"}
B::f(): Argument #2 must be of type string|int, null given, called in FILE on line 11
A1{"0":2,"k":3}
A::f(): Argument #3 must be of type int, string given, called in FILE on line 11
A::f(): Argument #2 must be of type int, null given, called in FILE on line 11
DA1{"0":2,"k":3}
D::f(): Argument #3 must be of type ?int, string given, called in FILE on line 11
DA1[]
anon1{"0":2,"k":3}
T@anonymous(): Argument #3 must be of type int, string given, called in FILE on line 11
T@anonymous(): Argument #2 must be of type int, null given, called in FILE on line 11
A1[2]

D::f(): Argument #2 must be of type ?int, string given, called in FILE on line 12
L11{"0":2,"k":3}
L11{"0":2,"k":3}
{"0":2,"k":3}
overL21{"0":2,"k":3}
L21{"0":2,"k":3}
{"0":2,"k":3}
L::q(): Argument #2 must be of type int, string given, called in FILE on line 7
L::q(): Argument #2 must be of type int, string given, called in FILE on line 9
L::__construct(): Argument #2 must be of type int, string given, called in FILE on line 8
L2::q(): Argument #2 must be of type int, string given, called in FILE on line 7
L::q(): Argument #2 must be of type int, string given, called in FILE on line 9
L::__construct(): Argument #2 must be of type int, string given, called in FILE on line 8
"#,
    );
}

/// A strict caller refuses to convert an element although the receiver's class is only known at
/// run time; the error names the class the call selects.
#[test]
fn test_runtime_unpack_applies_the_strict_caller_to_an_unknown_receiver() {
    assert_clean_output(
        r#"<?php
declare(strict_types=1);
class A { public function m(int $a, int ...$r): string { return 'A' . $a . json_encode($r); } }
class B { public function m(int $a, int ...$r): string { return 'B' . $a . json_encode($r); } }
class C extends B {}
function any(mixed $o, array $a): string { return $o->m(...$a); }
function either(A|B $o, array $a): string { return $o->m(...$a); }
foreach ([[0, 2, 'k' => 3], [0, '2'], [0, 'k' => null], [0, 1, 2.0]] as $a) {
    foreach ([new A, new B, new C] as $o) {
        foreach (['any', 'either'] as $f) {
            try {
                echo $f === 'any' ? any($o, $a) : either($o, $a), "\n";
            } catch (TypeError $e) {
                echo str_replace(__FILE__, 'FILE', $e->getMessage()), "\n";
            }
        }
    }
}
"#,
        r#"A0{"0":2,"k":3}
A0{"0":2,"k":3}
B0{"0":2,"k":3}
B0{"0":2,"k":3}
B0{"0":2,"k":3}
B0{"0":2,"k":3}
A::m(): Argument #2 must be of type int, string given, called in FILE on line 6
A::m(): Argument #2 must be of type int, string given, called in FILE on line 7
B::m(): Argument #2 must be of type int, string given, called in FILE on line 6
B::m(): Argument #2 must be of type int, string given, called in FILE on line 7
B::m(): Argument #2 must be of type int, string given, called in FILE on line 6
B::m(): Argument #2 must be of type int, string given, called in FILE on line 7
A::m(): Argument #2 must be of type int, null given, called in FILE on line 6
A::m(): Argument #2 must be of type int, null given, called in FILE on line 7
B::m(): Argument #2 must be of type int, null given, called in FILE on line 6
B::m(): Argument #2 must be of type int, null given, called in FILE on line 7
B::m(): Argument #2 must be of type int, null given, called in FILE on line 6
B::m(): Argument #2 must be of type int, null given, called in FILE on line 7
A::m(): Argument #3 must be of type int, float given, called in FILE on line 6
A::m(): Argument #3 must be of type int, float given, called in FILE on line 7
B::m(): Argument #3 must be of type int, float given, called in FILE on line 6
B::m(): Argument #3 must be of type int, float given, called in FILE on line 7
B::m(): Argument #3 must be of type int, float given, called in FILE on line 6
B::m(): Argument #3 must be of type int, float given, called in FILE on line 7
"#,
    );
}

/// A `mixed`, nullable or union receiver binds for the class it holds, and one without the
/// method keeps its own error.
#[test]
fn test_runtime_unpack_checks_unknown_and_missing_receivers() {
    assert_clean_output(
        r#"<?php
class A { function m(int $a, int ...$r) { return $a . json_encode($r); } static function s() {} }
class B { function m(int $a, int ...$r) { return "B" . $a . json_encode($r); } }
class D { function __call($n, $a) { return "call $n " . json_encode($a); } }
class E2 extends A { private int $z = 1; }
function x(mixed $o, array $a) { try { return $o->m(...$a); } catch (Error $e) { return get_class($e) . $e->getMessage(); } }
function y(?A $o, array $a) { try { return $o->m(...$a); } catch (Error $e) { return get_class($e) . $e->getMessage(); } }
function z(A|B|null $o, array $a) { try { return $o->m(...$a); } catch (Error $e) { return get_class($e) . $e->getMessage(); } }
foreach ([[1, "2"], [1, 'k' => 2], [1, "x"]] as $a) {
  foreach ([new A, new B, new E2, new D, null, 5] as $o) echo str_replace(__FILE__, 'FILE', x($o, $a)), "\n";
  foreach ([new A, null] as $o) echo str_replace(__FILE__, 'FILE', y($o, $a)), "\n";
  foreach ([new A, new B, null] as $o) echo str_replace(__FILE__, 'FILE', z($o, $a)), "\n";
}
"#,
        r#"1[2]
B1[2]
1[2]
call m [1,"2"]
ErrorCall to a member function m() on null
ErrorCall to a member function m() on int
1[2]
ErrorCall to a member function m() on null
1[2]
B1[2]
ErrorCall to a member function m() on null
1{"k":2}
B1{"k":2}
1{"k":2}
call m {"0":1,"k":2}
ErrorCall to a member function m() on null
ErrorCall to a member function m() on int
1{"k":2}
ErrorCall to a member function m() on null
1{"k":2}
B1{"k":2}
ErrorCall to a member function m() on null
TypeErrorA::m(): Argument #2 must be of type int, string given, called in FILE on line 6
TypeErrorB::m(): Argument #2 must be of type int, string given, called in FILE on line 6
TypeErrorA::m(): Argument #2 must be of type int, string given, called in FILE on line 6
call m [1,"x"]
ErrorCall to a member function m() on null
ErrorCall to a member function m() on int
TypeErrorA::m(): Argument #2 must be of type int, string given, called in FILE on line 7
ErrorCall to a member function m() on null
TypeErrorA::m(): Argument #2 must be of type int, string given, called in FILE on line 8
TypeErrorB::m(): Argument #2 must be of type int, string given, called in FILE on line 8
ErrorCall to a member function m() on null
"#,
    );
}

/// The body reads the collector as a plain `array`: argument introspection, generators, onward
/// unpacks, writes, and receivers whose class only the run time knows.
#[test]
fn test_runtime_unpack_collector_is_an_ordinary_array() {
    assert_clean_output(
        r#"<?php
function counted(int $a, int ...$r): string { return func_num_args() . json_encode(func_get_args()) . json_encode($r); }
function gen(int $a, int ...$r) { foreach ($r as $k => $v) { yield $k => $v + $a; } }
function total(int $a, int ...$r): int { return $r === [] ? $a : $a + total(...$r); }
function changed(int $a, string ...$r): array { $r[] = 'new'; unset($r[0]); ksort($r); return $r; }
class A { public function m(int $a, int ...$r) { return 'A' . $a . json_encode($r); } }
class B { public function m(int $a, int ...$r) { return 'B' . $a . json_encode($r); } }
function unknown(mixed $o, A|B $u, array $a) { return $o->m(...$a) . $u->m(...$a); }
function bad(): array { return ['bad' => 'x']; }
function go(array $a): void {
    echo counted(...$a), ' ', total(...$a), ' ', json_encode(changed(...$a)), ' ', unknown(new A, new B, $a), "\n";
    foreach (gen(...$a) as $k => $v) { echo $k, '=', $v, ';'; }
    try { gen(...$a, ...bad()); } catch (TypeError $e) { echo strstr($e->getMessage(), ', called', true); }
    echo "\n";
}
go([1, 2, 3]);
go([5]);
go([1, 2, 3, 4, 5]);
echo json_encode(changed(...json_decode('{"a":1,"z":"q","b":"p"}', true))), "\n";
"#,
        r#"3[1,2,3][2,3] 6 {"1":"3","2":"new"} A1[2,3]B1[2,3]
0=3;1=4;gen(): Argument #4 must be of type int, string given
1[5][] 5 [] A5[]B5[]
gen(): Argument #2 must be of type int, string given
5[1,2,3,4,5][2,3,4,5] 15 {"1":"3","2":"4","3":"5","4":"new"} A1[2,3,4,5]B1[2,3,4,5]
0=3;1=4;2=5;3=6;gen(): Argument #6 must be of type int, string given
{"b":"p","z":"q"}
"#,
    );
}

/// Sources that are not provably lists bind at run time as well.
#[test]
fn test_unpack_of_an_expression_or_keyed_local_fills_the_variadic() {
    assert_clean_output(
        r#"<?php
function f(int $a, int ...$r): string { return $a . json_encode($r); }
function returned(): array { return [1, 'k' => 3]; }
class Z {
    public array $p = [1, 2];
    public function own(): string { return f(...$this->p); }
    public function list(): array { return [1, 2, 3]; }
}
$keyed = ['k' => 3, 'a' => 1];
$list = [1, 2];
echo f(...returned()), f(...(new Z)->list()), (new Z)->own(), f(...$keyed), f(...$list), "\n";
echo f(...array_slice([1, 2, 3], 1)), f(...array_map(fn ($x) => $x + 1, [1, 2])), f(...($argc > 0 ? $list : [3])), "\n";
"#,
        r#"1{"k":3}1[2,3]1[2]1{"k":3}1[2]
2[3]2[3]1[2]
"#,
    );
}

/// Heap-allocated arguments are released once, whether the call returns or a check throws.
#[test]
fn test_runtime_unpack_releases_arguments_when_a_check_throws() {
    assert_clean_output(
        r#"<?php
class S { public function __construct(public string $n) {} public function __toString(): string { return $this->n . "!"; } }
interface T { public function f(int $x, int ...$r); }
class W implements T { public function __construct(string $a = "", string ...$r) { echo $a, json_encode($r); } public function f(int $x, int ...$r) { return $x . json_encode($r); } public static function s(int $x, S ...$r) { return $x . count($r); } }
class W2 extends W { public function f(int $x, int|string ...$r) { return "2" . $x . json_encode($r); } }
function f(string $a, string ...$r) { return $a . json_encode($r); }
function g(int $x, float ...$r) { foreach ($r as $k => $v) yield $k => $v + $x; }
function h(array $a, ?array ...$r) { $r[] = $a; return json_encode($r); }
function go(T $w, array $a, array $b, array $c) {
  try { echo f(...$a), "\n"; } catch (Throwable $e) { echo $e->getMessage() === "" ? "" : get_class($e), "\n"; }
  try { echo f(...$a, ...$b, extra: "x" . count($a)), "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
  try { new W(...$a); echo "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
  try { echo $w->f(...$b), W::s(...$c), "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
  try { foreach (g(...$b) as $k => $v) echo $k, "=", $v, ";"; echo "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
  try { echo h(...$c), "\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
}
$n = $argc;
for ($i = 0; $i < 3; $i++) foreach ([new W, new W2] as $w) {
  go($w, ["a" . $n, new S("b" . $i), "k" . $n => "v" . $i], [$n, 2, "q" . $n => 3], [1, new S("p"), "z" . $n => new S("q")]);
  go($w, ["a" . $n, new S("b" . $i), "k" . $n => [$i]], [$n, 2, "q" . $n => "str" . $n], [1, new S("p"), "z" . $n => "no" . $i]);
  go($w, ["zz" . $n => "u" . $i], [$n, 2, "x" => "str" . $n], [[1, "a" . $n], ["b" . $n => 2], null, "u" . $n => ["c" . $n]]);
  go($w, [], ["q" . $n => 5, 7], [new S("p"), "z" . $n => "no" . $i]);
}
"#,
        r#"[][]a1{"0":"b0!","k1":"v0"}
a1{"0":"b0!","1":"1","2":"2","k1":"v0","q1":"3","extra":"x3"}
a1{"0":"b0!","k1":"v0"}
1{"0":2,"q1":3}12
0=3;q1=4;
TypeError
TypeError
TypeError
TypeError
TypeError
TypeError
TypeError
ArgumentCountError
1{"0":"2","zz1":"u0","x":"str1","extra":"x1"}
{"zz1":"u0"}
Error
Error
{"0":{"b1":2},"1":null,"u1":["c1"],"2":[1,"a1"]}
ArgumentCountError
Error
[]
Error
Error
TypeError
a1{"0":"b0!","k1":"v0"}
a1{"0":"b0!","1":"1","2":"2","k1":"v0","q1":"3","extra":"x3"}
a1{"0":"b0!","k1":"v0"}
21{"0":2,"q1":3}12
0=3;q1=4;
TypeError
TypeError
TypeError
TypeError
21{"0":2,"q1":"str1"}TypeError
TypeError
TypeError
ArgumentCountError
1{"0":"2","zz1":"u0","x":"str1","extra":"x1"}
{"zz1":"u0"}
Error
Error
{"0":{"b1":2},"1":null,"u1":["c1"],"2":[1,"a1"]}
ArgumentCountError
Error
[]
Error
Error
TypeError
[][]a1{"0":"b1!","k1":"v1"}
a1{"0":"b1!","1":"1","2":"2","k1":"v1","q1":"3","extra":"x3"}
a1{"0":"b1!","k1":"v1"}
1{"0":2,"q1":3}12
0=3;q1=4;
TypeError
TypeError
TypeError
TypeError
TypeError
TypeError
TypeError
ArgumentCountError
1{"0":"2","zz1":"u1","x":"str1","extra":"x1"}
{"zz1":"u1"}
Error
Error
{"0":{"b1":2},"1":null,"u1":["c1"],"2":[1,"a1"]}
ArgumentCountError
Error
[]
Error
Error
TypeError
a1{"0":"b1!","k1":"v1"}
a1{"0":"b1!","1":"1","2":"2","k1":"v1","q1":"3","extra":"x3"}
a1{"0":"b1!","k1":"v1"}
21{"0":2,"q1":3}12
0=3;q1=4;
TypeError
TypeError
TypeError
TypeError
21{"0":2,"q1":"str1"}TypeError
TypeError
TypeError
ArgumentCountError
1{"0":"2","zz1":"u1","x":"str1","extra":"x1"}
{"zz1":"u1"}
Error
Error
{"0":{"b1":2},"1":null,"u1":["c1"],"2":[1,"a1"]}
ArgumentCountError
Error
[]
Error
Error
TypeError
[][]a1{"0":"b2!","k1":"v2"}
a1{"0":"b2!","1":"1","2":"2","k1":"v2","q1":"3","extra":"x3"}
a1{"0":"b2!","k1":"v2"}
1{"0":2,"q1":3}12
0=3;q1=4;
TypeError
TypeError
TypeError
TypeError
TypeError
TypeError
TypeError
ArgumentCountError
1{"0":"2","zz1":"u2","x":"str1","extra":"x1"}
{"zz1":"u2"}
Error
Error
{"0":{"b1":2},"1":null,"u1":["c1"],"2":[1,"a1"]}
ArgumentCountError
Error
[]
Error
Error
TypeError
a1{"0":"b2!","k1":"v2"}
a1{"0":"b2!","1":"1","2":"2","k1":"v2","q1":"3","extra":"x3"}
a1{"0":"b2!","k1":"v2"}
21{"0":2,"q1":3}12
0=3;q1=4;
TypeError
TypeError
TypeError
TypeError
21{"0":2,"q1":"str1"}TypeError
TypeError
TypeError
ArgumentCountError
1{"0":"2","zz1":"u2","x":"str1","extra":"x1"}
{"zz1":"u2"}
Error
Error
{"0":{"b1":2},"1":null,"u1":["c1"],"2":[1,"a1"]}
ArgumentCountError
Error
[]
Error
Error
TypeError
"#,
    );
}

/// A body that does not compile with a plain `array` collector is reported at the call.
#[test]
fn test_runtime_unpack_into_a_typed_only_body_is_a_compile_error() {
    let error = compile_cli_file_with_flags_expect_failure(
        r#"<?php
function merge(int $x, array ...$r): array { return array_merge($r[0], $r[1]); }
function run(array $a): array { return merge(...$a); }
echo count(run([1, [1], [2]]));
"#,
        &[],
    );
    assert!(
        error.contains("Unpacking an array that is only bound at run time into merge() is not supported"),
        "{error}"
    );
}

/// Names an unpack leaves before a named argument reach the variadic, and a repeated one is
/// refused.
#[test]
fn test_unpack_before_named_arguments_keeps_extra_names() {
    assert_clean_output(
        r#"<?php
function f(int $a, int $b = 7, int ...$rest) { return $a . "," . $b . json_encode($rest); }
function un($a, $b, ...$rest) { return $a . "," . $b . json_encode($rest) . count($rest); }
class K {
    public function f(int $a, int $b = 7, int ...$rest) { return $a . "," . $b . json_encode($rest); }
}
function g(array $m) { return f(...$m, a: 5); }
function h(array $m) { return (new K)->f(...$m, a: 5, q: 3); }
function t(callable $f, array $m) {
    try { echo $f($m), "|"; } catch (Error $e) { echo $e->getMessage(), "|"; }
}
foreach ([["b" => 2, "k" => 3], [1], ["a" => 1], ["q" => 4], []] as $m) { t('g', $m); t('h', $m); }
$args = ["b" => 20, "k" => 3];
echo "\n", f(...$args, a: 5), un(...$args, a: 5), f(...$args, a: 5, z: 6), un(...$args, a: 1), "\n";
"#,
        r#"5,2{"k":3}|5,2{"k":3,"q":3}|Named parameter $a overwrites previous argument|Named parameter $a overwrites previous argument|Named parameter $a overwrites previous argument|Named parameter $a overwrites previous argument|5,7{"q":4}|Named parameter $q overwrites previous argument|5,7[]|5,7{"q":3}|
5,20{"k":3}5,20{"k":3}15,20{"k":3,"z":6}1,20{"k":3}1
"#,
    );
}

/// A literal that unpacks another array binds every element, not a fixed number of them.
#[test]
fn test_literal_unpacking_a_runtime_array_binds_its_elements() {
    assert_clean_output(
        r#"<?php
function s(string $x, string ...$r): string { return $x . json_encode($r); }
function p(string $x, string $r = "D") { return $x . $r; }
class K { public function s(string $x, string ...$r) { return $x . json_encode($r); } }
function run(array $s) {
    echo s(...["q", ...$s]), s(...["q", ...$s, "z"]), s("p", ...["q", ...$s]), p(...["q", ...$s]);
    echo (new K)->s(...["q", ...$s]), "\n";
}
run(["a", "b"]);
run([]);
echo p(...["q", ...["r" => "v"]]);
function named(array $s) { return s(...["q", ...$s]) . p(...["q", ...$s]); }
echo named(["r" => "v"]), "\n";
$l = ["a", "b"];
echo s(...["q", ...$l]), s(...[...$l, ...$l]), p(...["q", ...["r"]]), "\n";
"#,
        r#"q["a","b"]q["a","b","z"]p["q","a","b"]qaq["a","b"]
q[]q["z"]p["q"]qDq[]
qvq{"r":"v"}qv
q["a","b"]a["b","a","b"]qr
"#,
    );
}

/// `new $class(...$array)` binds the arguments for the constructor of the class it names.
#[test]
fn test_runtime_class_construction_unpacks_into_the_variadic() {
    assert_clean_output(
        r#"<?php
class P0 {
    public $v;
    public function __construct(int $a, int ...$r) { $this->v = "P" . $a . json_encode($r); }
}
class D extends P0 {
    public function __construct(int $a, int ...$r) { parent::__construct($a, ...$r); $this->v .= "D"; }
}
class E1 extends P0 {}
class F { public $v; public function __construct(string $x = "x", ...$q) { $this->v = "F" . $x . json_encode($q); } }
class G { public $v; public function __construct($z = 9) { $this->v = "G" . json_encode($z); } }
function mk(string $c, array $a) {
    try { return (new $c(...$a))->v; } catch (Error $e) { return str_replace(__FILE__, 'F', $e->getMessage()); }
}
function ml(string $c) { $l = [4, 5, 6]; return (new $c(...$l))->v; }
foreach (['P0', 'D', 'E1', 'F'] as $c) {
    echo mk($c, [1, 2, 3]), mk($c, [1, 'k' => 3]), mk($c, ['5', '6']), ml($c), "\n";
}
echo mk('D', ['k' => 3, 'a' => 1]), mk('D', [1, "x"]), "\n", mk('D', []), "\n";
echo mk('G', [1]), mk('G', ['z' => 2]), mk('G', []), "\n";
"#,
        r#"P1[2,3]P1{"k":3}P5[6]P4[5,6]
P1[2,3]DP1{"k":3}DP5[6]DP4[5,6]D
P1[2,3]P1{"k":3}P5[6]P4[5,6]
F1[2,3]F1{"k":3}F5["6"]F4[5,6]
P1{"k":3}DD::__construct(): Argument #2 must be of type int, string given, called in F on line 13
Too few arguments to function D::__construct(), 0 passed in F on line 13 and exactly 1 expected
G1G2G9
"#,
    );
}

/// `count()` reads an `iterable`, the type of an untyped variadic that may hold names.
#[test]
fn test_count_accepts_an_iterable() {
    assert_clean_output(
        r#"<?php
class Cn implements IteratorAggregate, Countable {
    public function getIterator(): Iterator { return new ArrayIterator([1]); }
    public function count(): int { return 7; }
}
class Nc implements IteratorAggregate { public function getIterator(): Iterator { return new ArrayIterator([1]); } }
function f($a, $b, ...$rest) { return $a . "," . $b . "," . count($rest); }
$args = [0 => 10, "b" => 20];
echo f(...$args), "|", f(...$args, z: 5), "\n";
function c(iterable $x) { try { return count($x); } catch (TypeError $e) { return $e->getMessage(); } }
echo c([1, 2]), c(["a" => [1, 2]]), c([]), c(new Cn), c(new Nc), "\n";
"#,
        r#"10,20,0|10,20,1
2107count(): Argument #1 ($value) must be of type Countable|array, Nc given
"#,
    );
}

/// PHP checks and converts every fixed parameter, in order, before a variadic's elements: a refused
/// fixed argument runs no element's `__toString()`. Covers named, unpacked and positional calls to
/// functions, constructors and methods of a receiver of unknown class.
#[test]
fn test_fixed_parameters_are_bound_before_variadic_elements() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class T {
    public function __construct(public string $s) {}
    public function __toString(): string { echo "<", $this->s, ">"; return $this->s; }
}
class A {}
function any(mixed $v): mixed { return $v; }
function f(?int $a, string ...$rest) { return json_encode([$a, $rest]); }
function g(string $s, int|float $a, ?A $o = null, string ...$rest) { return json_encode([$s, $a, $rest]); }
class M {
    public function h(int $a, string ...$rest) { return json_encode([$a, $rest]); }
    public function g(string $s, int|float $a, string ...$rest) { return json_encode([$s, $a, $rest]); }
}
class N { public function __construct(?int $a, string ...$rest) { echo json_encode([$a, $rest]); } }
class P { public function h(int|string $a, string|int ...$rest) { return json_encode([$a, $rest]); } }
function show(callable $call) {
    try { echo $call(), "\n"; }
    catch (TypeError $e) { echo substr($e->getMessage(), 0, strpos($e->getMessage(), ", called")), "\n"; }
}
$t = any(new T("t"));
$s = any(new T("s"));
$m = any(new M);
$p = any(new P);
foreach ([any("x"), any("5")] as $v) {
    show(fn() => f(a: $v, k: $t));
    show(fn() => f(...[$v], k: $t));
    show(fn() => g(o: any(new M), a: $v, s: $s, k: $t));
    show(fn() => g(...[$s, $v], o: any(new A), k: $t));
    show(function () use ($v, $t) { new N(a: $v, k: $t); return ""; });
    show(fn() => $m->h($v, $t));
    show(fn() => $m->h(a: $v, k: $t));
    show(fn() => $m->h(...[$v], k: $t));
    show(fn() => $m->g($s, $v, $t));
    show(fn() => $m->g(a: $v, s: $s, k: $t));
    show(fn() => $p->h(a: any([1]), k: $t));
}
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"f(): Argument #1 ($a) must be of type ?int, string given
f(): Argument #1 ($a) must be of type ?int, string given
<s>g(): Argument #2 ($a) must be of type int|float, string given
<s>g(): Argument #2 ($a) must be of type int|float, string given
N::__construct(): Argument #1 ($a) must be of type ?int, string given
M::h(): Argument #1 ($a) must be of type int, string given
M::h(): Argument #1 ($a) must be of type int, string given
M::h(): Argument #1 ($a) must be of type int, string given
<s>M::g(): Argument #2 ($a) must be of type int|float, string given
<s>M::g(): Argument #2 ($a) must be of type int|float, string given
P::h(): Argument #1 ($a) must be of type string|int, array given
<t>[5,{"k":"t"}]
<t>[5,{"k":"t"}]
<s>g(): Argument #3 ($o) must be of type ?A, M given
<s><t>["s",5,{"k":"t"}]
<t>[5,{"k":"t"}]
<t>[5,["t"]]
<t>[5,{"k":"t"}]
<t>[5,{"k":"t"}]
<s><t>["s",5,["t"]]
<s><t>["s",5,{"k":"t"}]
P::h(): Argument #1 ($a) must be of type string|int, array given
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
