//! Purpose:
//! Runtime regressions for `mixed` arguments bound to declared scalars at the call site: unions
//! of scalars, the elements of a variadic passed one by one, and methods called on a receiver
//! whose class only the run time knows.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Such a value kept its own type, or was cast to the parameter's storage without a check.
//! - Every fixture runs under heap debug: a conversion or refusal happens while the other
//!   arguments are owned by the call.
//! - Expected output was produced by the PHP interpreter.

use crate::support::*;

/// Compiles `source` under heap debug and checks its output and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A union keeps a value of one of its types and converts or refuses any other, as the method the
/// receiver selects declares it.
#[test]
fn test_scalar_union_parameters_convert_runtime_values() {
    assert_clean_output(
        r#"<?php
class T { function __toString(): string { return "tt"; } }
class A {
    public function __construct(public int|float|null $p = null) {}
    public function n(int|float $r) { var_dump($r); }
    public static function s(?float $r) { var_dump($r); }
}
class B extends A { public function n(int|float|string $q) { var_dump($q); } }
class C extends A { public function n(mixed $r) { var_dump($r); } }
function i(?int $x) { var_dump($x); }
function u(string|bool $x) { var_dump($x); }
function s(?string $x) { var_dump($x); }
function on(A $o, mixed $v) { $o->n($v); }
function t(callable $f, mixed $v) {
    try { $f($v); } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
}
foreach (["2", 3.0, true, null, "x", [1], new T] as $v) {
    echo "--\n";
    t(fn(mixed $x) => i($x), $v);
    t(fn(mixed $x) => u($x), $v);
    t(fn(mixed $x) => s($x), $v);
    t(fn(mixed $x) => i(...['x' => $x]), $v);
    t(fn(mixed $x) => A::s($x), $v);
    t(fn(mixed $x) => var_dump((new A($x))->p), $v);
    t(fn(mixed $x) => on(new A, $x), $v);
    t(fn(mixed $x) => on(new B, $x), $v);
    t(fn(mixed $x) => on(new C, $x), $v);
}
"#,
        r#"--
int(2)
string(1) "2"
string(1) "2"
int(2)
float(2)
int(2)
int(2)
string(1) "2"
string(1) "2"
--
int(3)
string(1) "3"
string(1) "3"
int(3)
float(3)
float(3)
float(3)
float(3)
float(3)
--
int(1)
bool(true)
string(1) "1"
int(1)
float(1)
int(1)
int(1)
int(1)
bool(true)
--
NULL
u(): Argument #1 ($x) must be of type string|bool, null given, called in F on line 20
NULL
NULL
NULL
NULL
A::n(): Argument #1 ($r) must be of type int|float, null given, called in F on line 13
B::n(): Argument #1 ($q) must be of type string|int|float, null given, called in F on line 13
NULL
--
i(): Argument #1 ($x) must be of type ?int, string given, called in F on line 19
string(1) "x"
string(1) "x"
i(): Argument #1 ($x) must be of type ?int, string given, called in F on line 22
A::s(): Argument #1 ($r) must be of type ?float, string given, called in F on line 23
A::__construct(): Argument #1 ($p) must be of type int|float|null, string given, called in F on line 24
A::n(): Argument #1 ($r) must be of type int|float, string given, called in F on line 13
string(1) "x"
string(1) "x"
--
i(): Argument #1 ($x) must be of type ?int, array given, called in F on line 19
u(): Argument #1 ($x) must be of type string|bool, array given, called in F on line 20
s(): Argument #1 ($x) must be of type ?string, array given, called in F on line 21
i(): Argument #1 ($x) must be of type ?int, array given, called in F on line 22
A::s(): Argument #1 ($r) must be of type ?float, array given, called in F on line 23
A::__construct(): Argument #1 ($p) must be of type int|float|null, array given, called in F on line 24
A::n(): Argument #1 ($r) must be of type int|float, array given, called in F on line 13
B::n(): Argument #1 ($q) must be of type string|int|float, array given, called in F on line 13
array(1) {
  [0]=>
  int(1)
}
--
i(): Argument #1 ($x) must be of type ?int, T given, called in F on line 19
string(2) "tt"
string(2) "tt"
i(): Argument #1 ($x) must be of type ?int, T given, called in F on line 22
A::s(): Argument #1 ($r) must be of type ?float, T given, called in F on line 23
A::__construct(): Argument #1 ($p) must be of type int|float|null, T given, called in F on line 24
A::n(): Argument #1 ($r) must be of type int|float, T given, called in F on line 13
string(2) "tt"
object(T)#1 (0) {
}
"#,
    );
}

/// Under `strict_types=1` a union takes only its own types, plus an `int` for `float`.
#[test]
fn test_scalar_union_parameters_refuse_conversions_under_strict_types() {
    assert_clean_output(
        r#"<?php
declare(strict_types=1);
class T { function __toString(): string { return "tt"; } }
class A {
    public function __construct(public int|float|null $p = null) {}
    public function n(int|float $r) { var_dump($r); }
    public static function s(?float $r) { var_dump($r); }
}
class B extends A { public function n(int|float|string $q) { var_dump($q); } }
class C extends A { public function n(mixed $r) { var_dump($r); } }
function i(?int $x) { var_dump($x); }
function u(string|bool $x) { var_dump($x); }
function s(?string $x) { var_dump($x); }
function on(A $o, mixed $v) { $o->n($v); }
function t(callable $f, mixed $v) {
    try { $f($v); } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
}
foreach (["2", 3, true, null, "x", [1], new T] as $v) {
    echo "--\n";
    t(fn(mixed $x) => i($x), $v);
    t(fn(mixed $x) => u($x), $v);
    t(fn(mixed $x) => s($x), $v);
    t(fn(mixed $x) => i(...['x' => $x]), $v);
    t(fn(mixed $x) => A::s($x), $v);
    t(fn(mixed $x) => var_dump((new A($x))->p), $v);
    t(fn(mixed $x) => on(new A, $x), $v);
    t(fn(mixed $x) => on(new B, $x), $v);
    t(fn(mixed $x) => on(new C, $x), $v);
}
"#,
        r#"--
i(): Argument #1 ($x) must be of type ?int, string given, called in F on line 20
string(1) "2"
string(1) "2"
i(): Argument #1 ($x) must be of type ?int, string given, called in F on line 23
A::s(): Argument #1 ($r) must be of type ?float, string given, called in F on line 24
A::__construct(): Argument #1 ($p) must be of type int|float|null, string given, called in F on line 25
A::n(): Argument #1 ($r) must be of type int|float, string given, called in F on line 14
string(1) "2"
string(1) "2"
--
int(3)
u(): Argument #1 ($x) must be of type string|bool, int given, called in F on line 21
s(): Argument #1 ($x) must be of type ?string, int given, called in F on line 22
int(3)
float(3)
int(3)
int(3)
int(3)
int(3)
--
i(): Argument #1 ($x) must be of type ?int, true given, called in F on line 20
bool(true)
s(): Argument #1 ($x) must be of type ?string, true given, called in F on line 22
i(): Argument #1 ($x) must be of type ?int, true given, called in F on line 23
A::s(): Argument #1 ($r) must be of type ?float, true given, called in F on line 24
A::__construct(): Argument #1 ($p) must be of type int|float|null, true given, called in F on line 25
A::n(): Argument #1 ($r) must be of type int|float, true given, called in F on line 14
B::n(): Argument #1 ($q) must be of type string|int|float, true given, called in F on line 14
bool(true)
--
NULL
u(): Argument #1 ($x) must be of type string|bool, null given, called in F on line 21
NULL
NULL
NULL
NULL
A::n(): Argument #1 ($r) must be of type int|float, null given, called in F on line 14
B::n(): Argument #1 ($q) must be of type string|int|float, null given, called in F on line 14
NULL
--
i(): Argument #1 ($x) must be of type ?int, string given, called in F on line 20
string(1) "x"
string(1) "x"
i(): Argument #1 ($x) must be of type ?int, string given, called in F on line 23
A::s(): Argument #1 ($r) must be of type ?float, string given, called in F on line 24
A::__construct(): Argument #1 ($p) must be of type int|float|null, string given, called in F on line 25
A::n(): Argument #1 ($r) must be of type int|float, string given, called in F on line 14
string(1) "x"
string(1) "x"
--
i(): Argument #1 ($x) must be of type ?int, array given, called in F on line 20
u(): Argument #1 ($x) must be of type string|bool, array given, called in F on line 21
s(): Argument #1 ($x) must be of type ?string, array given, called in F on line 22
i(): Argument #1 ($x) must be of type ?int, array given, called in F on line 23
A::s(): Argument #1 ($r) must be of type ?float, array given, called in F on line 24
A::__construct(): Argument #1 ($p) must be of type int|float|null, array given, called in F on line 25
A::n(): Argument #1 ($r) must be of type int|float, array given, called in F on line 14
B::n(): Argument #1 ($q) must be of type string|int|float, array given, called in F on line 14
array(1) {
  [0]=>
  int(1)
}
--
i(): Argument #1 ($x) must be of type ?int, T given, called in F on line 20
u(): Argument #1 ($x) must be of type string|bool, T given, called in F on line 21
s(): Argument #1 ($x) must be of type ?string, T given, called in F on line 22
i(): Argument #1 ($x) must be of type ?int, T given, called in F on line 23
A::s(): Argument #1 ($r) must be of type ?float, T given, called in F on line 24
A::__construct(): Argument #1 ($p) must be of type int|float|null, T given, called in F on line 25
A::n(): Argument #1 ($r) must be of type int|float, T given, called in F on line 14
B::n(): Argument #1 ($q) must be of type string|int|float, T given, called in F on line 14
object(T)#1 (0) {
}
"#,
    );
}

/// Elements are converted or refused after every argument was evaluated and the fixed parameters
/// were checked.
#[test]
fn test_variadic_elements_passed_one_by_one_are_checked() {
    assert_clean_output(
        r#"<?php
class S {
    public function __construct(private string $n) {}
    public function __toString(): string { echo "[$this->n]"; return "s$this->n"; }
}
class M {
    public static function s(string ...$r) { return json_encode($r); }
    public function m(int ...$r) { return json_encode($r); }
}
interface I { public function i(int $a, bool ...$r); }
class I1 implements I { public function i(int $a, bool ...$r) { return $a . json_encode($r); } }
function f(int $a, string $b, int ...$r) { return $a . $b . json_encode($r); }
function n(?int ...$r) { foreach ($r as $x) { echo json_encode($x); } return count($r); }
function u(int|float ...$r) { return json_encode($r); }
function say($t, $v) { echo "<$t>"; return $v; }
function im(I $o, mixed $x) { return $o->i($x, $x); }
function t(callable $f) {
    try { echo $f(), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "\n"; }
}
function run(mixed $a, mixed $b, mixed $c) {
    echo "--\n";
    t(fn() => f($a, $b, $c, 4));
    t(fn() => f(say('a', $a), say('b', $b), say('c', $c), say('d', 1)));
    t(fn() => f(b: say('b', $b), a: say('a', $a), z: say('z', $c)));
    t(fn() => f($a, ...[$b, $c]));
    t(fn() => (new M)->m($c, 1, $c));
    t(fn() => M::s($c, $b));
    t(fn() => n($a, null, $c));
    t(fn() => u($c, 2));
    t(fn() => im(new I1, $a));
}
run("1", new S("1"), "2");
run(1, "b", true);
run("x", new S("2"), "y");
run(1, [], "y");
run(1, new S("3"), "y");
run(null, null, null);
run(1, "b", [1]);
"#,
        r#"--
[1]1s1[2,4]
<a><b><c><d>[1]1s1[2,1]
<b><a><z>[1]1s1{"z":2}
[1]1s1[2]
[2,1,2]
[1]["2","s1"]
1null23
[2,2]
1[true]
--
1b[1,4]
<a><b><c><d>1b[1,1]
<b><a><z>1b{"z":1}
1b[1]
[1,1,1]
["1","b"]
1null13
[1,2]
1[true]
--
f(): Argument #1 ($a) must be of type int, string given, called in F on line 22
<a><b><c><d>f(): Argument #1 ($a) must be of type int, string given, called in F on line 23
<b><a><z>f(): Argument #1 ($a) must be of type int, string given, called in F on line 24
f(): Argument #1 ($a) must be of type int, string given, called in F on line 25
M::m(): Argument #1 must be of type int, string given, called in F on line 26
[2]["y","s2"]
n(): Argument #1 must be of type ?int, string given, called in F on line 28
u(): Argument #1 must be of type int|float, string given, called in F on line 29
I1::i(): Argument #1 ($a) must be of type int, string given, called in F on line 16
--
f(): Argument #2 ($b) must be of type string, array given, called in F on line 22
<a><b><c><d>f(): Argument #2 ($b) must be of type string, array given, called in F on line 23
<b><a><z>f(): Argument #2 ($b) must be of type string, array given, called in F on line 24
f(): Argument #2 ($b) must be of type string, array given, called in F on line 25
M::m(): Argument #1 must be of type int, string given, called in F on line 26
M::s(): Argument #2 must be of type string, array given, called in F on line 27
n(): Argument #3 must be of type ?int, string given, called in F on line 28
u(): Argument #1 must be of type int|float, string given, called in F on line 29
1[true]
--
[3]f(): Argument #3 must be of type int, string given, called in F on line 22
<a><b><c><d>[3]f(): Argument #3 must be of type int, string given, called in F on line 23
<b><a><z>[3]f(): Argument #3 must be of type int, string given, called in F on line 24
[3]f(): Argument #3 must be of type int, string given, called in F on line 25
M::m(): Argument #1 must be of type int, string given, called in F on line 26
[3]["y","s3"]
n(): Argument #3 must be of type ?int, string given, called in F on line 28
u(): Argument #1 must be of type int|float, string given, called in F on line 29
1[true]
--
f(): Argument #1 ($a) must be of type int, null given, called in F on line 22
<a><b><c><d>f(): Argument #1 ($a) must be of type int, null given, called in F on line 23
<b><a><z>f(): Argument #1 ($a) must be of type int, null given, called in F on line 24
f(): Argument #1 ($a) must be of type int, null given, called in F on line 25
M::m(): Argument #1 must be of type int, null given, called in F on line 26
M::s(): Argument #1 must be of type string, null given, called in F on line 27
nullnullnull3
u(): Argument #1 must be of type int|float, null given, called in F on line 29
I1::i(): Argument #1 ($a) must be of type int, null given, called in F on line 16
--
f(): Argument #3 must be of type int, array given, called in F on line 22
<a><b><c><d>f(): Argument #3 must be of type int, array given, called in F on line 23
<b><a><z>f(): Argument #3 must be of type int, array given, called in F on line 24
f(): Argument #3 must be of type int, array given, called in F on line 25
M::m(): Argument #1 must be of type int, array given, called in F on line 26
M::s(): Argument #1 must be of type string, array given, called in F on line 27
n(): Argument #3 must be of type ?int, array given, called in F on line 28
u(): Argument #1 must be of type int|float, array given, called in F on line 29
1[true]
"#,
    );
}

/// A `mixed` or union receiver checks each argument as its own class declares it; a class without
/// the method and a value that is no object keep their own behaviour.
#[test]
fn test_unknown_receiver_binds_arguments_for_the_class_it_holds() {
    assert_clean_output(
        r#"<?php
class A {
    public function m(int $a) { return "A$a"; }
    public function s(string $q, ?int $z = null) { return $q . json_encode($z); }
    public function k(int $a, string $s = "d") { return "k$a$s"; }
}
class B {
    public function m(int $b) { return "B$b"; }
    public function s(string $q, ?int $z = null) { return "b$q" . json_encode($z); }
    public function k(int $a, string $s = "d") { return "K$a$s"; }
}
class C { public function m($b) { return "C" . json_encode($b); } public function s(...$q) { return json_encode($q); } }
class D { public function __call($n, $a) { return $n . json_encode($a); } }
function t(callable $f) {
    try { echo $f(), "|"; } catch (Error $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "|"; }
}
function any(mixed $o, mixed $v) {
    t(fn() => $o->m($v));
    t(fn() => $o->s($v));
    t(fn() => $o->s($v, $v));
    t(fn() => $o->m(...[$v]));
    echo "\n";
}
function both(A|B $o, mixed $v) {
    t(fn() => $o->m($v));
    t(fn() => $o->k(s: $v, a: $v));
    t(fn() => $o->k(...[$v]));
    echo "\n";
}
foreach ([1, "7", "x", null, true, [1]] as $v) {
    foreach ([new A, new B, new C, new D, null, 5] as $o) { any($o, $v); }
    both(new A, $v);
    both(new B, $v);
}
"#,
        r#"A1|1null|11|A1|
B1|b1null|b11|B1|
C1|[1]|[1,1]|C1|
m[1]|s[1]|s[1,1]|m[1]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A1|k11|k1d|
B1|K11|K1d|
A7|7null|77|A7|
B7|b7null|b77|B7|
C"7"|["7"]|["7","7"]|C"7"|
m["7"]|s["7"]|s["7","7"]|m["7"]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A7|k77|k7d|
B7|K77|K7d|
A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 18|xnull|A::s(): Argument #2 ($z) must be of type ?int, string given, called in F on line 20|A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 21|
B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 18|bxnull|B::s(): Argument #2 ($z) must be of type ?int, string given, called in F on line 20|B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 21|
C"x"|["x"]|["x","x"]|C"x"|
m["x"]|s["x"]|s["x","x"]|m["x"]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 25|A::k(): Argument #1 ($a) must be of type int, string given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, string given, called in F on line 27|
B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 25|B::k(): Argument #1 ($a) must be of type int, string given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, string given, called in F on line 27|
A::m(): Argument #1 ($a) must be of type int, null given, called in F on line 18|A::s(): Argument #1 ($q) must be of type string, null given, called in F on line 19|A::s(): Argument #1 ($q) must be of type string, null given, called in F on line 20|A::m(): Argument #1 ($a) must be of type int, null given, called in F on line 21|
B::m(): Argument #1 ($b) must be of type int, null given, called in F on line 18|B::s(): Argument #1 ($q) must be of type string, null given, called in F on line 19|B::s(): Argument #1 ($q) must be of type string, null given, called in F on line 20|B::m(): Argument #1 ($b) must be of type int, null given, called in F on line 21|
Cnull|[null]|[null,null]|Cnull|
m[null]|s[null]|s[null,null]|m[null]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, null given, called in F on line 25|A::k(): Argument #1 ($a) must be of type int, null given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, null given, called in F on line 27|
B::m(): Argument #1 ($b) must be of type int, null given, called in F on line 25|B::k(): Argument #1 ($a) must be of type int, null given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, null given, called in F on line 27|
A1|1null|11|A1|
B1|b1null|b11|B1|
Ctrue|[true]|[true,true]|Ctrue|
m[true]|s[true]|s[true,true]|m[true]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A1|k11|k1d|
B1|K11|K1d|
A::m(): Argument #1 ($a) must be of type int, array given, called in F on line 18|A::s(): Argument #1 ($q) must be of type string, array given, called in F on line 19|A::s(): Argument #1 ($q) must be of type string, array given, called in F on line 20|A::m(): Argument #1 ($a) must be of type int, array given, called in F on line 21|
B::m(): Argument #1 ($b) must be of type int, array given, called in F on line 18|B::s(): Argument #1 ($q) must be of type string, array given, called in F on line 19|B::s(): Argument #1 ($q) must be of type string, array given, called in F on line 20|B::m(): Argument #1 ($b) must be of type int, array given, called in F on line 21|
C[1]|[[1]]|[[1],[1]]|C[1]|
m[[1]]|s[[1]]|s[[1],[1]]|m[[1]]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, array given, called in F on line 25|A::k(): Argument #1 ($a) must be of type int, array given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, array given, called in F on line 27|
B::m(): Argument #1 ($b) must be of type int, array given, called in F on line 25|B::k(): Argument #1 ($a) must be of type int, array given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, array given, called in F on line 27|
"#,
    );
}

/// A strict caller converts nothing for a receiver of unknown class either.
#[test]
fn test_unknown_receiver_follows_a_strict_caller() {
    assert_clean_output(
        r#"<?php
declare(strict_types=1);
class A {
    public function m(int $a) { return "A$a"; }
    public function s(string $q, ?int $z = null) { return $q . json_encode($z); }
    public function k(int $a, string $s = "d") { return "k$a$s"; }
}
class B {
    public function m(int $b) { return "B$b"; }
    public function s(string $q, ?int $z = null) { return "b$q" . json_encode($z); }
    public function k(int $a, string $s = "d") { return "K$a$s"; }
}
class C { public function m($b) { return "C" . json_encode($b); } public function s(...$q) { return json_encode($q); } }
class D { public function __call($n, $a) { return $n . json_encode($a); } }
function t(callable $f) {
    try { echo $f(), "|"; } catch (Error $e) { echo str_replace(__FILE__, 'F', $e->getMessage()), "|"; }
}
function any(mixed $o, mixed $v) {
    t(fn() => $o->m($v));
    t(fn() => $o->s($v));
    t(fn() => $o->s($v, $v));
    t(fn() => $o->m(...[$v]));
    echo "\n";
}
function both(A|B $o, mixed $v) {
    t(fn() => $o->m($v));
    t(fn() => $o->k(s: $v, a: $v));
    t(fn() => $o->k(...[$v]));
    echo "\n";
}
foreach ([1, "7", "x", null, true, [1]] as $v) {
    foreach ([new A, new B, new C, new D, null, 5] as $o) { any($o, $v); }
    both(new A, $v);
    both(new B, $v);
}
"#,
        r#"A1|A::s(): Argument #1 ($q) must be of type string, int given, called in F on line 20|A::s(): Argument #1 ($q) must be of type string, int given, called in F on line 21|A1|
B1|B::s(): Argument #1 ($q) must be of type string, int given, called in F on line 20|B::s(): Argument #1 ($q) must be of type string, int given, called in F on line 21|B1|
C1|[1]|[1,1]|C1|
m[1]|s[1]|s[1,1]|m[1]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A1|A::k(): Argument #2 ($s) must be of type string, int given, called in F on line 27|k1d|
B1|B::k(): Argument #2 ($s) must be of type string, int given, called in F on line 27|K1d|
A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 19|7null|A::s(): Argument #2 ($z) must be of type ?int, string given, called in F on line 21|A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 22|
B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 19|b7null|B::s(): Argument #2 ($z) must be of type ?int, string given, called in F on line 21|B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 22|
C"7"|["7"]|["7","7"]|C"7"|
m["7"]|s["7"]|s["7","7"]|m["7"]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, string given, called in F on line 27|A::k(): Argument #1 ($a) must be of type int, string given, called in F on line 28|
B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, string given, called in F on line 27|B::k(): Argument #1 ($a) must be of type int, string given, called in F on line 28|
A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 19|xnull|A::s(): Argument #2 ($z) must be of type ?int, string given, called in F on line 21|A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 22|
B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 19|bxnull|B::s(): Argument #2 ($z) must be of type ?int, string given, called in F on line 21|B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 22|
C"x"|["x"]|["x","x"]|C"x"|
m["x"]|s["x"]|s["x","x"]|m["x"]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, string given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, string given, called in F on line 27|A::k(): Argument #1 ($a) must be of type int, string given, called in F on line 28|
B::m(): Argument #1 ($b) must be of type int, string given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, string given, called in F on line 27|B::k(): Argument #1 ($a) must be of type int, string given, called in F on line 28|
A::m(): Argument #1 ($a) must be of type int, null given, called in F on line 19|A::s(): Argument #1 ($q) must be of type string, null given, called in F on line 20|A::s(): Argument #1 ($q) must be of type string, null given, called in F on line 21|A::m(): Argument #1 ($a) must be of type int, null given, called in F on line 22|
B::m(): Argument #1 ($b) must be of type int, null given, called in F on line 19|B::s(): Argument #1 ($q) must be of type string, null given, called in F on line 20|B::s(): Argument #1 ($q) must be of type string, null given, called in F on line 21|B::m(): Argument #1 ($b) must be of type int, null given, called in F on line 22|
Cnull|[null]|[null,null]|Cnull|
m[null]|s[null]|s[null,null]|m[null]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, null given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, null given, called in F on line 27|A::k(): Argument #1 ($a) must be of type int, null given, called in F on line 28|
B::m(): Argument #1 ($b) must be of type int, null given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, null given, called in F on line 27|B::k(): Argument #1 ($a) must be of type int, null given, called in F on line 28|
A::m(): Argument #1 ($a) must be of type int, true given, called in F on line 19|A::s(): Argument #1 ($q) must be of type string, true given, called in F on line 20|A::s(): Argument #1 ($q) must be of type string, true given, called in F on line 21|A::m(): Argument #1 ($a) must be of type int, true given, called in F on line 22|
B::m(): Argument #1 ($b) must be of type int, true given, called in F on line 19|B::s(): Argument #1 ($q) must be of type string, true given, called in F on line 20|B::s(): Argument #1 ($q) must be of type string, true given, called in F on line 21|B::m(): Argument #1 ($b) must be of type int, true given, called in F on line 22|
Ctrue|[true]|[true,true]|Ctrue|
m[true]|s[true]|s[true,true]|m[true]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, true given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, true given, called in F on line 27|A::k(): Argument #1 ($a) must be of type int, true given, called in F on line 28|
B::m(): Argument #1 ($b) must be of type int, true given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, true given, called in F on line 27|B::k(): Argument #1 ($a) must be of type int, true given, called in F on line 28|
A::m(): Argument #1 ($a) must be of type int, array given, called in F on line 19|A::s(): Argument #1 ($q) must be of type string, array given, called in F on line 20|A::s(): Argument #1 ($q) must be of type string, array given, called in F on line 21|A::m(): Argument #1 ($a) must be of type int, array given, called in F on line 22|
B::m(): Argument #1 ($b) must be of type int, array given, called in F on line 19|B::s(): Argument #1 ($q) must be of type string, array given, called in F on line 20|B::s(): Argument #1 ($q) must be of type string, array given, called in F on line 21|B::m(): Argument #1 ($b) must be of type int, array given, called in F on line 22|
C[1]|[[1]]|[[1],[1]]|C[1]|
m[[1]]|s[[1]]|s[[1],[1]]|m[[1]]|
Call to a member function m() on null|Call to a member function s() on null|Call to a member function s() on null|Call to a member function m() on null|
Call to a member function m() on int|Call to a member function s() on int|Call to a member function s() on int|Call to a member function m() on int|
A::m(): Argument #1 ($a) must be of type int, array given, called in F on line 26|A::k(): Argument #1 ($a) must be of type int, array given, called in F on line 27|A::k(): Argument #1 ($a) must be of type int, array given, called in F on line 28|
B::m(): Argument #1 ($b) must be of type int, array given, called in F on line 26|B::k(): Argument #1 ($a) must be of type int, array given, called in F on line 27|B::k(): Argument #1 ($a) must be of type int, array given, called in F on line 28|
"#,
    );
}
