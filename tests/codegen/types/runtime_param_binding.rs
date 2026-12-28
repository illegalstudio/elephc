//! Purpose:
//! End-to-end coverage for binding runtime-typed arguments to every kind of declared parameter:
//! class, `self`, `array`, `iterable`, `callable`, `object`, nullable, union and variadic.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` stdout; `__FILE__` is replaced so the "called in"
//!   path is stable. Closures carry the name PHP gives them since 8.4.
//! - Values are routed through `mixed` so the checker cannot decide the binding, and lossy
//!   conversions, which also print a deprecation, are covered by `mixed_scalar_param_guards`.

use super::*;

/// The issue's repro: static methods called through every callable form with an array, class,
/// nullable `self` or variadic parameter.
#[test]
fn test_issue_calls_through_a_callable() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
function t(string $n, callable $f): void {
    echo $n, ": ";
    try { $f(); } catch (Error $e) { echo get_class($e), " ", str_replace(__FILE__, "F", $e->getMessage()); }
    echo "\n";
}
class P {}
class Q {}
class A {
    public static function s(array $q): void { echo "s ", count($q); }
    public static function o(P $p): void { echo "o ", get_class($p); }
    public static function v(string ...$m): void { echo implode(",", $m); }
    public static function me(?self $a): void { echo $a === null ? "null" : "self"; }
}
$cases = [['s', 'zz'], ['s', [1, 2]], ['o', new Q()], ['o', null], ['o', new P()], ['v', [1]], ['v', 5], ['me', null], ['me', new P()], ['me', new A()]];
foreach ($cases as [$name, $value]) {
    t($name, function () use ($name, $value) { call_user_func(['A', $name], $value); });
    t($name, function () use ($name, $value) { call_user_func_array("A::$name", [$value]); });
    t($name, function () use ($name, $value) { $f = "A::$name"; $f($value); });
}
"#,
    );
    assert_eq!(out, r#"s: TypeError A::s(): Argument #1 ($q) must be of type array, string given, called in F on line 18
s: TypeError A::s(): Argument #1 ($q) must be of type array, string given, called in F on line 19
s: TypeError A::s(): Argument #1 ($q) must be of type array, string given, called in F on line 20
s: s 2
s: s 2
s: s 2
o: TypeError A::o(): Argument #1 ($p) must be of type P, Q given, called in F on line 18
o: TypeError A::o(): Argument #1 ($p) must be of type P, Q given, called in F on line 19
o: TypeError A::o(): Argument #1 ($p) must be of type P, Q given, called in F on line 20
o: TypeError A::o(): Argument #1 ($p) must be of type P, null given, called in F on line 18
o: TypeError A::o(): Argument #1 ($p) must be of type P, null given, called in F on line 19
o: TypeError A::o(): Argument #1 ($p) must be of type P, null given, called in F on line 20
o: o P
o: o P
o: o P
v: TypeError A::v(): Argument #1 must be of type string, array given, called in F on line 18
v: TypeError A::v(): Argument #1 must be of type string, array given, called in F on line 19
v: TypeError A::v(): Argument #1 must be of type string, array given, called in F on line 20
v: 5
v: 5
v: 5
me: null
me: null
me: null
me: TypeError A::me(): Argument #1 ($a) must be of type ?A, P given, called in F on line 18
me: TypeError A::me(): Argument #1 ($a) must be of type ?A, P given, called in F on line 19
me: TypeError A::me(): Argument #1 ($a) must be of type ?A, P given, called in F on line 20
me: self
me: self
me: self
"#);
}

/// Every kind of declared type against every kind of runtime value, called directly.
#[test]
fn test_direct_calls_bind_like_php() {
    let out = compile_and_run(
        r#"<?php
class S { public function __toString(): string { return "S!"; } }
class P {}
$vals = ['zz', '12', 2.0, true, null, [1], new S, new P, STDIN, 7, "1e2", ' 12', '12 '];
function ni(?int $p) { return $p; }
function ia(int|array $p) { return $p; }
function ifb(int|float|bool $p) { return $p; }
function sa(string|array|null $p) { return $p; }
function sf(string|false $p) { return $p; }
function ps(P|string $p) { return $p; }
function pn(?P $p) { return $p; }
function po(P $p) { return $p; }
function ob(object $p) { return $p; }
function ar(array $p) { return $p; }
function it(iterable $p) { return $p; }
function ca(callable $p) { return $p; }
function vs(string ...$m) { return $m; }
function vn(int $x, ?float ...$m) { return $m; }
function show(mixed $v): string { return is_resource($v) ? "resource" : (is_object($v) ? get_class($v) : (is_array($v) ? count($v) . ":" . show($v[0]) : var_export($v, true))); }
foreach ($vals as $i => $v) {
    echo "case $i\n";
    try { echo show(ni($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ia($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ifb($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(sa($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(sf($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ps($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(pn($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(po($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ob($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ar($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(it($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ca($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(vs($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(vn($vals[1], 1, $v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"case 0
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 22
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 23
true
'zz'
'zz'
'zz'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 28
po(): Argument #1 ($p) must be of type P, string given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 33
1:'zz'
vn(): Argument #3 must be of type ?float, string given, called in F on line 35
case 1
12
12
12
'12'
'12'
'12'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 28
po(): Argument #1 ($p) must be of type P, string given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 33
1:'12'
2:1.0
case 2
2
2
2.0
'2'
'2'
'2'
pn(): Argument #1 ($p) must be of type ?P, float given, called in F on line 28
po(): Argument #1 ($p) must be of type P, float given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, float given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, float given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, float given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, float given, called in F on line 33
1:'2'
2:1.0
case 3
1
1
true
'1'
'1'
'1'
pn(): Argument #1 ($p) must be of type ?P, true given, called in F on line 28
po(): Argument #1 ($p) must be of type P, true given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, true given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, true given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, true given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, true given, called in F on line 33
1:'1'
2:1.0
case 4
NULL
ia(): Argument #1 ($p) must be of type array|int, null given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, null given, called in F on line 24
NULL
sf(): Argument #1 ($p) must be of type string|false, null given, called in F on line 26
ps(): Argument #1 ($p) must be of type P|string, null given, called in F on line 27
NULL
po(): Argument #1 ($p) must be of type P, null given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, null given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, null given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, null given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, null given, called in F on line 33
vs(): Argument #1 must be of type string, null given, called in F on line 34
2:1.0
case 5
ni(): Argument #1 ($p) must be of type ?int, array given, called in F on line 22
1:1
ifb(): Argument #1 ($p) must be of type int|float|bool, array given, called in F on line 24
1:1
sf(): Argument #1 ($p) must be of type string|false, array given, called in F on line 26
ps(): Argument #1 ($p) must be of type P|string, array given, called in F on line 27
pn(): Argument #1 ($p) must be of type ?P, array given, called in F on line 28
po(): Argument #1 ($p) must be of type P, array given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, array given, called in F on line 30
1:1
1:1
ca(): Argument #1 ($p) must be of type callable, array given, called in F on line 33
vs(): Argument #1 must be of type string, array given, called in F on line 34
vn(): Argument #3 must be of type ?float, array given, called in F on line 35
case 6
ni(): Argument #1 ($p) must be of type ?int, S given, called in F on line 22
ia(): Argument #1 ($p) must be of type array|int, S given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, S given, called in F on line 24
'S!'
'S!'
'S!'
pn(): Argument #1 ($p) must be of type ?P, S given, called in F on line 28
po(): Argument #1 ($p) must be of type P, S given, called in F on line 29
S
ar(): Argument #1 ($p) must be of type array, S given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, S given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, S given, called in F on line 33
1:'S!'
vn(): Argument #3 must be of type ?float, S given, called in F on line 35
case 7
ni(): Argument #1 ($p) must be of type ?int, P given, called in F on line 22
ia(): Argument #1 ($p) must be of type array|int, P given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, P given, called in F on line 24
sa(): Argument #1 ($p) must be of type array|string|null, P given, called in F on line 25
sf(): Argument #1 ($p) must be of type string|false, P given, called in F on line 26
P
P
P
P
ar(): Argument #1 ($p) must be of type array, P given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, P given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, P given, called in F on line 33
vs(): Argument #1 must be of type string, P given, called in F on line 34
vn(): Argument #3 must be of type ?float, P given, called in F on line 35
case 8
ni(): Argument #1 ($p) must be of type ?int, resource given, called in F on line 22
ia(): Argument #1 ($p) must be of type array|int, resource given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, resource given, called in F on line 24
sa(): Argument #1 ($p) must be of type array|string|null, resource given, called in F on line 25
sf(): Argument #1 ($p) must be of type string|false, resource given, called in F on line 26
ps(): Argument #1 ($p) must be of type P|string, resource given, called in F on line 27
pn(): Argument #1 ($p) must be of type ?P, resource given, called in F on line 28
po(): Argument #1 ($p) must be of type P, resource given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, resource given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, resource given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, resource given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, resource given, called in F on line 33
vs(): Argument #1 must be of type string, resource given, called in F on line 34
vn(): Argument #3 must be of type ?float, resource given, called in F on line 35
case 9
7
7
7
'7'
'7'
'7'
pn(): Argument #1 ($p) must be of type ?P, int given, called in F on line 28
po(): Argument #1 ($p) must be of type P, int given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, int given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, int given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, int given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, int given, called in F on line 33
1:'7'
2:1.0
case 10
100
100
100.0
'1e2'
'1e2'
'1e2'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 28
po(): Argument #1 ($p) must be of type P, string given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 33
1:'1e2'
2:1.0
case 11
12
12
12
' 12'
' 12'
' 12'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 28
po(): Argument #1 ($p) must be of type P, string given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 33
1:' 12'
2:1.0
case 12
12
12
12
'12 '
'12 '
'12 '
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 28
po(): Argument #1 ($p) must be of type P, string given, called in F on line 29
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 30
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 31
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 32
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 33
1:'12 '
2:1.0
"#);
}

/// The same matrix from a `strict_types=1` caller.
#[test]
fn test_direct_calls_bind_like_php_in_strict_mode() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class S { public function __toString(): string { return "S!"; } }
class P {}
$vals = ['zz', '12', 2.0, true, null, [1], new S, new P, STDIN, 7, "1e2", ' 12', '12 '];
function ni(?int $p) { return $p; }
function ia(int|array $p) { return $p; }
function ifb(int|float|bool $p) { return $p; }
function sa(string|array|null $p) { return $p; }
function sf(string|false $p) { return $p; }
function ps(P|string $p) { return $p; }
function pn(?P $p) { return $p; }
function po(P $p) { return $p; }
function ob(object $p) { return $p; }
function ar(array $p) { return $p; }
function it(iterable $p) { return $p; }
function ca(callable $p) { return $p; }
function vs(string ...$m) { return $m; }
function vn(int $x, ?float ...$m) { return $m; }
function show(mixed $v): string { return is_resource($v) ? "resource" : (is_object($v) ? get_class($v) : (is_array($v) ? count($v) . ":" . show($v[0]) : var_export($v, true))); }
foreach ($vals as $i => $v) {
    echo "case $i\n";
    try { echo show(ni($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ia($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ifb($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(sa($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(sf($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ps($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(pn($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(po($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ob($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ar($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(it($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(ca($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(vs($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    try { echo show(vn($vals[1], 1, $v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
    );
    assert_eq!(out, r#"case 0
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 25
'zz'
'zz'
'zz'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 29
po(): Argument #1 ($p) must be of type P, string given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 34
1:'zz'
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 1
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 25
'12'
'12'
'12'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 29
po(): Argument #1 ($p) must be of type P, string given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 34
1:'12'
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 2
ni(): Argument #1 ($p) must be of type ?int, float given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, float given, called in F on line 24
2.0
sa(): Argument #1 ($p) must be of type array|string|null, float given, called in F on line 26
sf(): Argument #1 ($p) must be of type string|false, float given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, float given, called in F on line 28
pn(): Argument #1 ($p) must be of type ?P, float given, called in F on line 29
po(): Argument #1 ($p) must be of type P, float given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, float given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, float given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, float given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, float given, called in F on line 34
vs(): Argument #1 must be of type string, float given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 3
ni(): Argument #1 ($p) must be of type ?int, true given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, true given, called in F on line 24
true
sa(): Argument #1 ($p) must be of type array|string|null, true given, called in F on line 26
sf(): Argument #1 ($p) must be of type string|false, true given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, true given, called in F on line 28
pn(): Argument #1 ($p) must be of type ?P, true given, called in F on line 29
po(): Argument #1 ($p) must be of type P, true given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, true given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, true given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, true given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, true given, called in F on line 34
vs(): Argument #1 must be of type string, true given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 4
NULL
ia(): Argument #1 ($p) must be of type array|int, null given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, null given, called in F on line 25
NULL
sf(): Argument #1 ($p) must be of type string|false, null given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, null given, called in F on line 28
NULL
po(): Argument #1 ($p) must be of type P, null given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, null given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, null given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, null given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, null given, called in F on line 34
vs(): Argument #1 must be of type string, null given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 5
ni(): Argument #1 ($p) must be of type ?int, array given, called in F on line 23
1:1
ifb(): Argument #1 ($p) must be of type int|float|bool, array given, called in F on line 25
1:1
sf(): Argument #1 ($p) must be of type string|false, array given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, array given, called in F on line 28
pn(): Argument #1 ($p) must be of type ?P, array given, called in F on line 29
po(): Argument #1 ($p) must be of type P, array given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, array given, called in F on line 31
1:1
1:1
ca(): Argument #1 ($p) must be of type callable, array given, called in F on line 34
vs(): Argument #1 must be of type string, array given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 6
ni(): Argument #1 ($p) must be of type ?int, S given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, S given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, S given, called in F on line 25
sa(): Argument #1 ($p) must be of type array|string|null, S given, called in F on line 26
sf(): Argument #1 ($p) must be of type string|false, S given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, S given, called in F on line 28
pn(): Argument #1 ($p) must be of type ?P, S given, called in F on line 29
po(): Argument #1 ($p) must be of type P, S given, called in F on line 30
S
ar(): Argument #1 ($p) must be of type array, S given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, S given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, S given, called in F on line 34
vs(): Argument #1 must be of type string, S given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 7
ni(): Argument #1 ($p) must be of type ?int, P given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, P given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, P given, called in F on line 25
sa(): Argument #1 ($p) must be of type array|string|null, P given, called in F on line 26
sf(): Argument #1 ($p) must be of type string|false, P given, called in F on line 27
P
P
P
P
ar(): Argument #1 ($p) must be of type array, P given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, P given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, P given, called in F on line 34
vs(): Argument #1 must be of type string, P given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 8
ni(): Argument #1 ($p) must be of type ?int, resource given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, resource given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, resource given, called in F on line 25
sa(): Argument #1 ($p) must be of type array|string|null, resource given, called in F on line 26
sf(): Argument #1 ($p) must be of type string|false, resource given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, resource given, called in F on line 28
pn(): Argument #1 ($p) must be of type ?P, resource given, called in F on line 29
po(): Argument #1 ($p) must be of type P, resource given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, resource given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, resource given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, resource given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, resource given, called in F on line 34
vs(): Argument #1 must be of type string, resource given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 9
7
7
7
sa(): Argument #1 ($p) must be of type array|string|null, int given, called in F on line 26
sf(): Argument #1 ($p) must be of type string|false, int given, called in F on line 27
ps(): Argument #1 ($p) must be of type P|string, int given, called in F on line 28
pn(): Argument #1 ($p) must be of type ?P, int given, called in F on line 29
po(): Argument #1 ($p) must be of type P, int given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, int given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, int given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, int given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, int given, called in F on line 34
vs(): Argument #1 must be of type string, int given, called in F on line 35
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 10
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 25
'1e2'
'1e2'
'1e2'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 29
po(): Argument #1 ($p) must be of type P, string given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 34
1:'1e2'
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 11
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 25
' 12'
' 12'
' 12'
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 29
po(): Argument #1 ($p) must be of type P, string given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 34
1:' 12'
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
case 12
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 25
'12 '
'12 '
'12 '
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 29
po(): Argument #1 ($p) must be of type P, string given, called in F on line 30
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 31
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 32
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 33
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 34
1:'12 '
vn(): Argument #1 ($x) must be of type int, string given, called in F on line 36
"#);
}

/// The same matrix through `call_user_func_array()`.
#[test]
fn test_call_user_func_array_binds_like_php() {
    let out = compile_and_run(
        r#"<?php
class S { public function __toString(): string { return "S!"; } }
class P {}
$vals = ['zz', '12', 2.0, true, null, [1], new S, new P, STDIN, 7, "1e2", ' 12', '12 '];
function ni(?int $p) { return $p; }
function ia(int|array $p) { return $p; }
function ifb(int|float|bool $p) { return $p; }
function sa(string|array|null $p) { return $p; }
function sf(string|false $p) { return $p; }
function ps(P|string $p) { return $p; }
function pn(?P $p) { return $p; }
function po(P $p) { return $p; }
function ob(object $p) { return $p; }
function ar(array $p) { return $p; }
function it(iterable $p) { return $p; }
function ca(callable $p) { return $p; }
function vs(string ...$m) { return $m; }
function vn(int $x, ?float ...$m) { return $m; }
function show(mixed $v): string { return is_resource($v) ? "resource" : (is_object($v) ? get_class($v) : (is_array($v) ? count($v) . ":" . show($v[0]) : var_export($v, true))); }
foreach (['ni', 'ia', 'ifb', 'sa', 'sf', 'ps', 'pn', 'po', 'ob', 'ar', 'it', 'ca', 'vs'] as $f) {
    echo $f, "\n";
    foreach ($vals as $v) {
        try { echo show(call_user_func_array($f, [$v])), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    }
}
"#,
    );
    assert_eq!(out, r#"ni
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 23
12
2
1
NULL
ni(): Argument #1 ($p) must be of type ?int, array given, called in F on line 23
ni(): Argument #1 ($p) must be of type ?int, S given, called in F on line 23
ni(): Argument #1 ($p) must be of type ?int, P given, called in F on line 23
ni(): Argument #1 ($p) must be of type ?int, resource given, called in F on line 23
7
100
12
12
ia
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 23
12
2
1
ia(): Argument #1 ($p) must be of type array|int, null given, called in F on line 23
1:1
ia(): Argument #1 ($p) must be of type array|int, S given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, P given, called in F on line 23
ia(): Argument #1 ($p) must be of type array|int, resource given, called in F on line 23
7
100
12
12
ifb
true
12
2.0
true
ifb(): Argument #1 ($p) must be of type int|float|bool, null given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, array given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, S given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, P given, called in F on line 23
ifb(): Argument #1 ($p) must be of type int|float|bool, resource given, called in F on line 23
7
100.0
12
12
sa
'zz'
'12'
'2'
'1'
NULL
1:1
'S!'
sa(): Argument #1 ($p) must be of type array|string|null, P given, called in F on line 23
sa(): Argument #1 ($p) must be of type array|string|null, resource given, called in F on line 23
'7'
'1e2'
' 12'
'12 '
sf
'zz'
'12'
'2'
'1'
sf(): Argument #1 ($p) must be of type string|false, null given, called in F on line 23
sf(): Argument #1 ($p) must be of type string|false, array given, called in F on line 23
'S!'
sf(): Argument #1 ($p) must be of type string|false, P given, called in F on line 23
sf(): Argument #1 ($p) must be of type string|false, resource given, called in F on line 23
'7'
'1e2'
' 12'
'12 '
ps
'zz'
'12'
'2'
'1'
ps(): Argument #1 ($p) must be of type P|string, null given, called in F on line 23
ps(): Argument #1 ($p) must be of type P|string, array given, called in F on line 23
'S!'
P
ps(): Argument #1 ($p) must be of type P|string, resource given, called in F on line 23
'7'
'1e2'
' 12'
'12 '
pn
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, float given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, true given, called in F on line 23
NULL
pn(): Argument #1 ($p) must be of type ?P, array given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, S given, called in F on line 23
P
pn(): Argument #1 ($p) must be of type ?P, resource given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, int given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 23
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 23
po
po(): Argument #1 ($p) must be of type P, string given, called in F on line 23
po(): Argument #1 ($p) must be of type P, string given, called in F on line 23
po(): Argument #1 ($p) must be of type P, float given, called in F on line 23
po(): Argument #1 ($p) must be of type P, true given, called in F on line 23
po(): Argument #1 ($p) must be of type P, null given, called in F on line 23
po(): Argument #1 ($p) must be of type P, array given, called in F on line 23
po(): Argument #1 ($p) must be of type P, S given, called in F on line 23
P
po(): Argument #1 ($p) must be of type P, resource given, called in F on line 23
po(): Argument #1 ($p) must be of type P, int given, called in F on line 23
po(): Argument #1 ($p) must be of type P, string given, called in F on line 23
po(): Argument #1 ($p) must be of type P, string given, called in F on line 23
po(): Argument #1 ($p) must be of type P, string given, called in F on line 23
ob
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, float given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, true given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, null given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, array given, called in F on line 23
S
P
ob(): Argument #1 ($p) must be of type object, resource given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, int given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 23
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 23
ar
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, float given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, true given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, null given, called in F on line 23
1:1
ar(): Argument #1 ($p) must be of type array, S given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, P given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, resource given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, int given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 23
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 23
it
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, float given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, true given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, null given, called in F on line 23
1:1
it(): Argument #1 ($p) must be of type Traversable|array, S given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, P given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, resource given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, int given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 23
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 23
ca
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, float given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, true given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, null given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, array given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, S given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, P given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, resource given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, int given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 23
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 23
vs
1:'zz'
1:'12'
1:'2'
1:'1'
vs(): Argument #1 must be of type string, null given, called in F on line 23
vs(): Argument #1 must be of type string, array given, called in F on line 23
1:'S!'
vs(): Argument #1 must be of type string, P given, called in F on line 23
vs(): Argument #1 must be of type string, resource given, called in F on line 23
1:'7'
1:'1e2'
1:' 12'
1:'12 '
"#);
}

/// The same matrix through `$f($v)` from a `strict_types=1` caller.
#[test]
fn test_dynamic_calls_bind_like_php_in_strict_mode() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class S { public function __toString(): string { return "S!"; } }
class P {}
$vals = ['zz', '12', 2.0, true, null, [1], new S, new P, STDIN, 7, "1e2", ' 12', '12 '];
function ni(?int $p) { return $p; }
function ia(int|array $p) { return $p; }
function ifb(int|float|bool $p) { return $p; }
function sa(string|array|null $p) { return $p; }
function sf(string|false $p) { return $p; }
function ps(P|string $p) { return $p; }
function pn(?P $p) { return $p; }
function po(P $p) { return $p; }
function ob(object $p) { return $p; }
function ar(array $p) { return $p; }
function it(iterable $p) { return $p; }
function ca(callable $p) { return $p; }
function vs(string ...$m) { return $m; }
function vn(int $x, ?float ...$m) { return $m; }
function show(mixed $v): string { return is_resource($v) ? "resource" : (is_object($v) ? get_class($v) : (is_array($v) ? count($v) . ":" . show($v[0]) : var_export($v, true))); }
foreach (['ni', 'ia', 'ifb', 'sa', 'sf', 'ps', 'pn', 'po', 'ob', 'ar', 'it', 'ca', 'vs'] as $f) {
    echo $f, "\n";
    foreach ($vals as $v) {
        try { echo show($f($v)), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    }
}
"#,
    );
    assert_eq!(out, r#"ni
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, float given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, true given, called in F on line 24
NULL
ni(): Argument #1 ($p) must be of type ?int, array given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, S given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, P given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, resource given, called in F on line 24
7
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 24
ni(): Argument #1 ($p) must be of type ?int, string given, called in F on line 24
ia
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, float given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, true given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, null given, called in F on line 24
1:1
ia(): Argument #1 ($p) must be of type array|int, S given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, P given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, resource given, called in F on line 24
7
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ia(): Argument #1 ($p) must be of type array|int, string given, called in F on line 24
ifb
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 24
2.0
true
ifb(): Argument #1 ($p) must be of type int|float|bool, null given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, array given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, S given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, P given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, resource given, called in F on line 24
7
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 24
ifb(): Argument #1 ($p) must be of type int|float|bool, string given, called in F on line 24
sa
'zz'
'12'
sa(): Argument #1 ($p) must be of type array|string|null, float given, called in F on line 24
sa(): Argument #1 ($p) must be of type array|string|null, true given, called in F on line 24
NULL
1:1
sa(): Argument #1 ($p) must be of type array|string|null, S given, called in F on line 24
sa(): Argument #1 ($p) must be of type array|string|null, P given, called in F on line 24
sa(): Argument #1 ($p) must be of type array|string|null, resource given, called in F on line 24
sa(): Argument #1 ($p) must be of type array|string|null, int given, called in F on line 24
'1e2'
' 12'
'12 '
sf
'zz'
'12'
sf(): Argument #1 ($p) must be of type string|false, float given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, true given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, null given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, array given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, S given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, P given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, resource given, called in F on line 24
sf(): Argument #1 ($p) must be of type string|false, int given, called in F on line 24
'1e2'
' 12'
'12 '
ps
'zz'
'12'
ps(): Argument #1 ($p) must be of type P|string, float given, called in F on line 24
ps(): Argument #1 ($p) must be of type P|string, true given, called in F on line 24
ps(): Argument #1 ($p) must be of type P|string, null given, called in F on line 24
ps(): Argument #1 ($p) must be of type P|string, array given, called in F on line 24
ps(): Argument #1 ($p) must be of type P|string, S given, called in F on line 24
P
ps(): Argument #1 ($p) must be of type P|string, resource given, called in F on line 24
ps(): Argument #1 ($p) must be of type P|string, int given, called in F on line 24
'1e2'
' 12'
'12 '
pn
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, float given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, true given, called in F on line 24
NULL
pn(): Argument #1 ($p) must be of type ?P, array given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, S given, called in F on line 24
P
pn(): Argument #1 ($p) must be of type ?P, resource given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, int given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 24
pn(): Argument #1 ($p) must be of type ?P, string given, called in F on line 24
po
po(): Argument #1 ($p) must be of type P, string given, called in F on line 24
po(): Argument #1 ($p) must be of type P, string given, called in F on line 24
po(): Argument #1 ($p) must be of type P, float given, called in F on line 24
po(): Argument #1 ($p) must be of type P, true given, called in F on line 24
po(): Argument #1 ($p) must be of type P, null given, called in F on line 24
po(): Argument #1 ($p) must be of type P, array given, called in F on line 24
po(): Argument #1 ($p) must be of type P, S given, called in F on line 24
P
po(): Argument #1 ($p) must be of type P, resource given, called in F on line 24
po(): Argument #1 ($p) must be of type P, int given, called in F on line 24
po(): Argument #1 ($p) must be of type P, string given, called in F on line 24
po(): Argument #1 ($p) must be of type P, string given, called in F on line 24
po(): Argument #1 ($p) must be of type P, string given, called in F on line 24
ob
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, float given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, true given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, null given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, array given, called in F on line 24
S
P
ob(): Argument #1 ($p) must be of type object, resource given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, int given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 24
ob(): Argument #1 ($p) must be of type object, string given, called in F on line 24
ar
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, float given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, true given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, null given, called in F on line 24
1:1
ar(): Argument #1 ($p) must be of type array, S given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, P given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, resource given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, int given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 24
ar(): Argument #1 ($p) must be of type array, string given, called in F on line 24
it
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, float given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, true given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, null given, called in F on line 24
1:1
it(): Argument #1 ($p) must be of type Traversable|array, S given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, P given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, resource given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, int given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 24
it(): Argument #1 ($p) must be of type Traversable|array, string given, called in F on line 24
ca
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, float given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, true given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, null given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, array given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, S given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, P given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, resource given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, int given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 24
ca(): Argument #1 ($p) must be of type callable, string given, called in F on line 24
vs
1:'zz'
1:'12'
vs(): Argument #1 must be of type string, float given, called in F on line 24
vs(): Argument #1 must be of type string, true given, called in F on line 24
vs(): Argument #1 must be of type string, null given, called in F on line 24
vs(): Argument #1 must be of type string, array given, called in F on line 24
vs(): Argument #1 must be of type string, S given, called in F on line 24
vs(): Argument #1 must be of type string, P given, called in F on line 24
vs(): Argument #1 must be of type string, resource given, called in F on line 24
vs(): Argument #1 must be of type string, int given, called in F on line 24
1:'1e2'
1:' 12'
1:'12 '
"#);
}

/// A typed variadic binds each collected element after the regular parameters, once every
/// argument was evaluated, for positional, unpacked and named arguments.
#[test]
fn test_typed_variadics_bind_each_element() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
function t(string $n, callable $f): void {
    echo $n, ": ";
    try { $f(); } catch (Error $e) { echo get_class($e), " ", str_replace(__FILE__, "F", $e->getMessage()); }
    echo "\n";
}
class P { public function __construct(public int $i = 0) {} }
class Q {}
class Str { public function __toString(): string { echo "<ts>"; return "str"; } }
function say(string $s): mixed { echo "[$s]"; return $s; }
function va(int $a, string ...$r) { echo $a, " ", json_encode($r); }
function vp(P ...$p) { foreach ($p as $x) { echo $x->i; } }
function vn(?int ...$n) { echo json_encode($n); }
function vu(int|array ...$n) { echo json_encode($n); }
function vr(array ...$n) { echo json_encode($n); }
function vb(bool ...$n) { echo json_encode($n); }
function vf(float ...$n) { var_dump($n[0]); }
function vc(callable ...$n) { foreach ($n as $x) { echo $x("abc"); } }
t("convert", function () { va(m('1'), m(5), m(1.5), m(true), 'x'); });
t("stringable", function () { va(1, m(new Str), 'x'); });
t("bad element", function () { va(1, 'a', m([1])); });
t("regular first", function () { va(m('zz'), 'a', m([1])); });
t("args first", function () { va(1, m([1]), say('late')); });
t("static scalar", function () { va(1, 5, 6.5); });
t("spread", function () { $x = m([1, 2.5, 'x']); va(1, ...$x); });
t("spread bad", function () { $x = m([1, null]); va(1, ...$x); });
t("spread list", function () { $x = [1, 2]; va(1, ...$x); });
t("named", function () { va(1, m(4), k: m(9)); });
t("named bad", function () { va(1, m(4), k: m([]), j: 'q'); });
t("class", function () { vp(m(new P(1)), m(new P(2))); });
t("class bad", function () { vp(m(new P(1)), m(new Q)); });
t("nullable", function () { vn(m(null), m('1'), 3); });
t("union", function () { vu(m([1]), m('1'), 3); });
t("union bad", function () { vu(m([1]), m('x')); });
t("array", function () { vr(m([1]), [2]); });
t("array bad", function () { vr(m([1]), m('x')); });
t("bool", function () { vb(m(1), m(''), true); });
t("float", function () { vf(m('2.5')); });
t("callable", function () { vc(m('strtoupper'), m('strrev')); });
t("callable bad", function () { vc(m('strtoupper'), m('no_such')); });
"#,
    );
    assert_eq!(out, r#"convert: 1 ["5","1.5","1","x"]
stringable: <ts>1 ["str","x"]
bad element: TypeError va(): Argument #3 must be of type string, array given, called in F on line 22
regular first: TypeError va(): Argument #1 ($a) must be of type int, string given, called in F on line 23
args first: [late]TypeError va(): Argument #2 must be of type string, array given, called in F on line 24
static scalar: 1 ["5","6.5"]
spread: 1 ["1","2.5","x"]
spread bad: TypeError va(): Argument #3 must be of type string, null given, called in F on line 27
spread list: 1 ["1","2"]
named: 1 {"0":"4","k":"9"}
named bad: TypeError va(): Argument #3 must be of type string, array given, called in F on line 30
class: 12
class bad: TypeError vp(): Argument #2 must be of type P, Q given, called in F on line 32
nullable: [null,1,3]
union: [[1],1,3]
union bad: TypeError vu(): Argument #2 must be of type array|int, string given, called in F on line 35
array: [[1],[2]]
array bad: TypeError vr(): Argument #2 must be of type array, string given, called in F on line 37
bool: [true,false,true]
float: float(2.5)

callable: ABCcba
callable bad: TypeError vc(): Argument #2 must be of type callable, string given, called in F on line 41
"#);
}

/// The same variadic calls from a `strict_types=1` caller, without the statically refused one.
#[test]
fn test_typed_variadics_bind_each_element_in_strict_mode() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function m(mixed $v): mixed { return $v; }
function t(string $n, callable $f): void {
    echo $n, ": ";
    try { $f(); } catch (Error $e) { echo get_class($e), " ", str_replace(__FILE__, "F", $e->getMessage()); }
    echo "\n";
}
class P { public function __construct(public int $i = 0) {} }
class Q {}
class Str { public function __toString(): string { echo "<ts>"; return "str"; } }
function say(string $s): mixed { echo "[$s]"; return $s; }
function va(int $a, string ...$r) { echo $a, " ", json_encode($r); }
function vp(P ...$p) { foreach ($p as $x) { echo $x->i; } }
function vn(?int ...$n) { echo json_encode($n); }
function vu(int|array ...$n) { echo json_encode($n); }
function vr(array ...$n) { echo json_encode($n); }
function vb(bool ...$n) { echo json_encode($n); }
function vf(float ...$n) { var_dump($n[0]); }
function vc(callable ...$n) { foreach ($n as $x) { echo $x("abc"); } }
t("convert", function () { va(m('1'), m(5), m(1.5), m(true), 'x'); });
t("stringable", function () { va(1, m(new Str), 'x'); });
t("bad element", function () { va(1, 'a', m([1])); });
t("regular first", function () { va(m('zz'), 'a', m([1])); });
t("args first", function () { va(1, m([1]), say('late')); });
t("spread", function () { $x = m([1, 2.5, 'x']); va(1, ...$x); });
t("spread bad", function () { $x = m([1, null]); va(1, ...$x); });
t("named", function () { va(1, m(4), k: m(9)); });
t("named bad", function () { va(1, m(4), k: m([]), j: 'q'); });
t("class", function () { vp(m(new P(1)), m(new P(2))); });
t("class bad", function () { vp(m(new P(1)), m(new Q)); });
t("nullable", function () { vn(m(null), m('1'), 3); });
t("union", function () { vu(m([1]), m('1'), 3); });
t("union bad", function () { vu(m([1]), m('x')); });
t("array", function () { vr(m([1]), [2]); });
t("array bad", function () { vr(m([1]), m('x')); });
t("bool", function () { vb(m(1), m(''), true); });
t("float", function () { vf(m('2.5')); });
t("callable", function () { vc(m('strtoupper'), m('strrev')); });
t("callable bad", function () { vc(m('strtoupper'), m('no_such')); });
"#,
    );
    assert_eq!(out, r#"convert: TypeError va(): Argument #1 ($a) must be of type int, string given, called in F on line 21
stringable: TypeError va(): Argument #2 must be of type string, Str given, called in F on line 22
bad element: TypeError va(): Argument #3 must be of type string, array given, called in F on line 23
regular first: TypeError va(): Argument #1 ($a) must be of type int, string given, called in F on line 24
args first: [late]TypeError va(): Argument #2 must be of type string, array given, called in F on line 25
spread: TypeError va(): Argument #2 must be of type string, int given, called in F on line 26
spread bad: TypeError va(): Argument #2 must be of type string, int given, called in F on line 27
named: TypeError va(): Argument #2 must be of type string, int given, called in F on line 28
named bad: TypeError va(): Argument #2 must be of type string, int given, called in F on line 29
class: 12
class bad: TypeError vp(): Argument #2 must be of type P, Q given, called in F on line 31
nullable: TypeError vn(): Argument #2 must be of type ?int, string given, called in F on line 32
union: TypeError vu(): Argument #2 must be of type array|int, string given, called in F on line 33
union bad: TypeError vu(): Argument #2 must be of type array|int, string given, called in F on line 34
array: [[1],[2]]
array bad: TypeError vr(): Argument #2 must be of type array, string given, called in F on line 36
bool: TypeError vb(): Argument #1 must be of type bool, int given, called in F on line 37
float: TypeError vf(): Argument #1 must be of type float, string given, called in F on line 38
callable: ABCcba
callable bad: TypeError vc(): Argument #2 must be of type callable, string given, called in F on line 40
"#);
}

/// Methods, constructors, `__invoke()`, first-class callables and compatible overrides.
#[test]
fn test_methods_bind_like_php() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
function t(string $n, callable $f): void {
    echo $n, ": ";
    try { $f(); } catch (Error $e) { echo get_class($e), " ", str_replace(__FILE__, "F", $e->getMessage()); }
    echo "\n";
}
class A {
    public function __construct(public ?int $z = null) {}
    public function x(?int $a) { echo static::class, " "; var_dump($a); }
    public static function s(self $p) { echo get_class($p); }
    public function u(self|array $p) { echo gettype($p); }
    public function vv(self ...$p) { echo count($p); }
    public static function d(int|string $p = 5) { var_dump($p); }
    public function __invoke(?int $k) { var_dump($k); }
}
class B extends A { public function x(?int $a, $b = 1) { echo "B "; parent::x($a); } }
$bad = m('zz'); $n12 = m('12');
foreach ([new A, new B] as $o) {
    t("direct", function () use ($o, $n12) { $o->x($n12); });
    t("direct bad", function () use ($o, $bad) { $o->x($bad); });
    t("array callable", function () use ($o, $n12) { call_user_func([$o, 'x'], $n12); });
    t("array callable bad", function () use ($o, $bad) { call_user_func_array([$o, 'x'], [$bad]); });
    t("dynamic bad", function () use ($o, $bad) { $f = [$o, 'x']; $f($bad); });
}
t("ctor", function () use ($n12) { var_dump((new A($n12))->z); });
t("ctor bad", function () use ($bad) { new A($bad); });
t("self", function () { A::s(m(new B)); });
t("self bad", function () use ($bad) { A::s($bad); });
t("self|array", function () { (new A)->u(m([1])); });
t("self|array bad", function () use ($bad) { (new A)->u($bad); });
t("self variadic", function () { $a = new A; $a->vv(m($a), $a); });
t("self variadic bad", function () use ($bad) { $a = new A; $a->vv(m($a), $bad); });
t("self variadic callable", function () use ($bad) { $a = new A; call_user_func([$a, 'vv'], $a, $a); echo " "; call_user_func([$a, 'vv'], $a, $bad); });
t("invoke", function () use ($n12) { $a = new A; $a($n12); });
t("invoke bad", function () use ($bad) { $a = new A; $a($bad); });
t("first class", function () use ($n12) { $f = (new A)->x(...); $f($n12); });
t("first class bad", function () use ($bad) { $f = (new A)->x(...); $f($bad); });
t("default", function () { $f = m('A::d'); call_user_func($f); call_user_func($f, m('q')); });
t("default bad", function () { A::d(m([])); });
"#,
    );
    assert_eq!(out, r#"direct: A int(12)

direct bad: TypeError A::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 21
array callable: A int(12)

array callable bad: TypeError A::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 23
dynamic bad: TypeError A::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 24
direct: B B int(12)

direct bad: TypeError B::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 21
array callable: B B int(12)

array callable bad: TypeError B::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 23
dynamic bad: TypeError B::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 24
ctor: int(12)

ctor bad: TypeError A::__construct(): Argument #1 ($z) must be of type ?int, string given, called in F on line 27
self: B
self bad: TypeError A::s(): Argument #1 ($p) must be of type A, string given, called in F on line 29
self|array: array
self|array bad: TypeError A::u(): Argument #1 ($p) must be of type A|array, string given, called in F on line 31
self variadic: 2
self variadic bad: TypeError A::vv(): Argument #2 must be of type A, string given, called in F on line 33
self variadic callable: 2 TypeError A::vv(): Argument #2 must be of type A, string given, called in F on line 34
invoke: int(12)

invoke bad: TypeError A::__invoke(): Argument #1 ($k) must be of type ?int, string given, called in F on line 36
first class: A int(12)

first class bad: TypeError A::x(): Argument #1 ($a) must be of type ?int, string given, called in F on line 38
default: int(5)
string(1) "q"

default bad: TypeError A::d(): Argument #1 ($p) must be of type string|int, array given, called in F on line 40
"#);
}

/// A callback an internal function invokes is checked without a "called in" part, and a call
/// whose result is unused still throws inside its `try`.
#[test]
fn test_callbacks_of_internal_functions_omit_the_calling_line() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
function t(string $n, callable $f): void {
    echo $n, ": ";
    try { $f(); } catch (Error $e) { echo get_class($e), " ", str_replace(__FILE__, "F", $e->getMessage()); }
    echo "\n";
}
class A { public static function ar(array $q) { return count($q); } public static function n(?int $q) { return $q; } }
$name = m('A::ar');
t("array_map", function () { echo json_encode(array_map('A::n', [m('12'), null, 3])); });
t("array_map bad", function () { array_map('A::n', [m('zz')]); });
t("array_map class", function () use ($name) { array_map($name, [[1], 2]); });
t("user call", function () use ($name) { call_user_func($name, 2); });
t("discarded", function () { array_map(fn(?int $q) => $q, [m([])]); echo "not reached"; });
"#,
    );
    assert_eq!(out, r#"array_map: [12,null,3]
array_map bad: TypeError A::n(): Argument #1 ($q) must be of type ?int, string given
array_map class: TypeError A::ar(): Argument #1 ($q) must be of type array, int given
user call: TypeError A::ar(): Argument #1 ($q) must be of type array, int given, called in F on line 13
discarded: TypeError {closure:{closure:F:14}:14}(): Argument #1 ($q) must be of type ?int, array given
"#);
}

/// A container unpacked into a closure's typed variadic keeps its string keys, whether its
/// layout is known to the checker or only at run time, and every element is converted. So does
/// a function called with a name after the unpacked list.
#[test]
fn test_unpacked_string_keys_reach_a_typed_closure_variadic() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
$ints = function (int ...$r) { echo json_encode($r), "\n"; };
$strings = function (string ...$r) { echo json_encode($r), "\n"; };
$t = ['k' => 3]; $strings(...$t);
$u = m(['k' => '4', 'j' => 5]); $ints(...$u); $strings(...$u);
$v = m([1, 'q' => '2']); $ints(...$v);
$w = m(['7', 8]); $ints(...$w);
function after(int $a, string ...$r): void { echo json_encode($r), "\n"; }
after(...[1, 2], k: 'lit'); after(...[1, m(2)], k: 5);
$x = m(['a' => 1, 'b' => 'zz']);
try { $ints(...$x); } catch (TypeError $e) { echo strstr($e->getMessage(), 'Argument'), "\n"; }
"#,
    );
    let out = out.split(", called in").next().unwrap();
    assert_eq!(
        out,
        "{\"k\":\"3\"}\n{\"k\":4,\"j\":5}\n{\"k\":\"4\",\"j\":\"5\"}\n{\"0\":1,\"q\":2}\n[7,8]\n\
         {\"0\":\"2\",\"k\":\"lit\"}\n{\"0\":\"2\",\"k\":\"5\"}\n\
         Argument #1 must be of type int, string given"
    );
}

/// An element that is itself a call to a typed variadic leaves the outer collector's own
/// binding in place, for a direct, an unpacked and a named tail.
#[test]
fn test_nested_typed_variadic_calls_bind_both_collectors() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
function inner(int ...$x): mixed { return $x[0] + 1; }
function outer(string ...$x): void { echo json_encode($x), "\n"; }
outer(inner(m("4")));
outer(m(7), inner(m("4")), m(8));
outer(...[inner(m("1"))], k: inner(m("5")));
$c = function (string ...$x) { echo json_encode($x), "\n"; };
$c(inner(m("4")), m(3));
"#,
    );
    assert_eq!(out, "[\"5\"]\n[\"7\",\"5\",\"8\"]\n{\"0\":\"2\",\"k\":\"6\"}\n[\"5\",\"3\"]\n");
}

/// A program that can `eval()` still tries the scalar members once no function has the name.
#[test]
fn test_callable_union_converts_scalars_beside_a_runtime_eval() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
function f(callable|int $x): void { var_dump($x); }
$code = $argc > 0 ? 'echo "evaluated\n";' : '';
eval($code);
foreach (["12", "strlen", "nope"] as $v) {
    try { f(m($v)); } catch (TypeError $e) { echo strstr($e->getMessage(), ', called', true), "\n"; }
    try { m('f')($v); } catch (TypeError $e) { echo strstr($e->getMessage(), ', called', true), "\n"; }
}
"#,
    );
    let refused = "f(): Argument #1 ($x) must be of type callable|int, string given\n";
    assert_eq!(out, format!(
        "evaluated\nint(12)\nint(12)\nstring(6) \"strlen\"\nstring(6) \"strlen\"\n{refused}{refused}"
    ));
}

/// The refusal names the original call, not a call an earlier argument's `__toString()` made.
#[test]
fn test_refusal_after_a_stringable_argument_names_the_original_call() {
    let out = compile_and_run(
        r#"<?php
class T { public function __toString(): string { return call_user_func(m('sub'), "s"); } }
function sub(string $s): string { return $s; }
function m(mixed $v): mixed { return $v; }
function f(?string $a, ?int $b): void { echo "body\n"; }
function g(string $a, int $b): void { echo "body\n"; }
foreach (['f', 'g'] as $n) {
    try { m($n)(m(new T), m("bad")); } catch (TypeError $e) { echo substr($e->getMessage(), -7), "\n"; }
    try { call_user_func($n, m(new T), m("bad")); } catch (TypeError $e) { echo substr($e->getMessage(), -7), "\n"; }
}
"#,
    );
    assert_eq!(out, " line 8\n line 9\n line 8\n line 9\n");
}

/// A value that is not callable from the callee's class is refused before a later argument,
/// while a private or protected method that class can call still binds.
#[test]
fn test_callable_of_a_method_is_checked_from_its_class_in_argument_order() {
    let out = compile_and_run(
        r#"<?php
function m(mixed $v): mixed { return $v; }
class P {
    private function priv(): void {}
    private static function sp(): void {}
    public static function f(callable $a, array $b): void { echo "ok\n"; }
}
class K extends P { protected function kp(): void {} }
class O { private function hid(): void {} }
$show = function (callable $call): void {
    try { $call(); } catch (TypeError $e) { echo substr($e->getMessage(), 8, 11), "\n"; }
};
foreach ([[new P, 'priv'], [new K, 'PRIV'], ['P', 'sp'], [1], ['P', 'nope'], [new O, 'hid'], new O, 'P::nope'] as $v) {
    $show(fn() => P::f(m($v), m('bad')));
    $show(fn() => call_user_func(m('P::f'), m($v), m('bad')));
}
P::f(m([new P, 'priv']), m([]));
"#,
    );
    let bound = "Argument #2\n".repeat(6);
    let refused = "Argument #1\n".repeat(10);
    assert_eq!(out, format!("{bound}{refused}ok\n"));
}

/// A named entry of a typed variadic holds its own reference to a closure, so the caller's
/// closure and its captures outlive every call.
#[test]
fn test_named_variadic_closure_survives_the_call() {
    let out = compile_and_run(
        r#"<?php
function f(callable ...$xs): void { foreach ($xs as $k => $x) echo $k, ':', $x(), "\n"; }
function g(string $s): void {
    $o = str_repeat($s, 3);
    $c = function () use ($o) { return $o; };
    for ($i = 0; $i < 3; $i++) call_user_func_array(strtolower('F'), ['cb' => $c]);
    $pad = str_repeat('q', 9);
    echo $c(), $pad, "\n";
}
g('ab');
"#,
    );
    assert_eq!(out, "cb:ababab\ncb:ababab\ncb:ababab\nabababqqqqqqqqq\n");
}

/// Verifies the elements of a typed variadic are counted and bound when the call goes through a
/// builtin whose own result type the checker recorded: the binding's internal builtin calls must
/// not take that type, which made their `int` result a pointer.
#[test]
fn test_typed_variadic_binding_ignores_the_calling_builtin_result_type() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function last(callable ...$xs) { $r = ''; foreach ($xs as $x) { $r = $x(); } return $r; }
function name(callable ...$xs) { return 'z'; }
function joined(int ...$xs) { $r = ''; foreach ($xs as $x) { $r .= $x . ';'; } return $r; }
$k = str_repeat('q', $argc + 1);
$c = function () use ($k) { return $k; };
echo call_user_func('last', $c), "\n";
echo call_user_func_array('last', [$c, $c]), "\n";
echo call_user_func('name', $c), "\n";
echo call_user_func('joined', $argc, (string) ($argc + 1)), "\n";
echo call_user_func_array('joined', ['a' => '7', 'b' => $argc]), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "qq\nqq\nz\n1;2;\n7;1;\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A call through a base-class receiver checks a `callable` argument from the class of the
/// override it runs: that class's private methods bind there and nowhere else, and the
/// arguments are still checked in parameter order.
#[test]
fn test_callable_for_an_override_is_checked_from_the_override_class() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public function run(callable $c, int $n): string { return "base"; }
    public static function st(callable $c): string { return "base"; }
    public function late(mixed $c): string { return static::st($c); }
}
class Child extends Base {
    private function secret(): void {}
    public function run(callable $c, int $n): string { return "child"; }
    public static function st(callable $c): string { return "child"; }
}
class Other extends Base {
    private function own(): void {}
    public function run(callable $c, int $n): string { return "other"; }
}
function id(mixed $v): mixed { return $v; }
function make(int $n): Base { return $n === 0 ? new Base() : ($n === 1 ? new Child() : new Other()); }
$show = function (Closure $f): void {
    try { echo $f(), "\n"; } catch (TypeError $e) { echo explode(',', $e->getMessage())[0], "\n"; }
};
foreach ([0, 1, 2] as $i) {
    $o = make($i);
    foreach ([[make(1), 'secret'], [make(2), 'own']] as $c) {
        $show(fn() => $o->run(id($c), id(1)));
        $show(fn() => $o->run(id($c), id('bad')));
        $show(fn() => $o->late($c));
    }
}
"#,
    );
    let no = |class: &str, method: &str| {
        format!("{class}::{method}(): Argument #1 ($c) must be of type callable\n")
    };
    let refused = |class: &str, st: &str| no(class, "run").repeat(2) + &no(st, "st");
    let expected = [
        refused("Base", "Base"),
        refused("Base", "Base"),
        "child\nChild::run(): Argument #2 ($n) must be of type int\nchild\n".to_string(),
        refused("Child", "Child"),
        refused("Other", "Base"),
        format!("other\nOther::run(): Argument #2 ($n) must be of type int\n{}", no("Base", "st")),
    ]
    .concat();
    assert_eq!(out, expected);
}

/// Two classes with the same `callable ...$xs` signature each check their callbacks from their
/// own class, and an instance method called through a callable reads its elements back as the
/// values the caller passed.
#[test]
fn test_callable_variadic_methods_do_not_share_their_class_scope() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    private function pa(): void {}
    public function go(callable ...$xs): string { return "A" . count($xs); }
}
class B {
    private function pb(): void {}
    public function go(callable ...$xs): string { return "B" . count($xs); }
}
function id(mixed $v): mixed { return $v; }
function show(callable $f, mixed ...$xs): void {
    try { echo call_user_func_array($f, $xs), "\n"; }
    catch (TypeError $e) { echo explode(',', $e->getMessage())[0], "\n"; }
}
$a = new A(); $b = new B();
foreach ([[$a, 'go'], [$b, 'go'], $a->go(...), $b->go(...)] as $f) {
    show($f, 'strlen');
    show($f, id([$a, 'pa']), 'strlen');
    show($f, 'strlen', id([$b, 'pb']));
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    let refused = |class: &str, n: u8| format!("{class}::go(): Argument #{n} must be of type callable\n");
    let block = format!("A1\nA2\n{}B1\n{}B2\n", refused("A", 2), refused("B", 1));
    assert_eq!(out.stdout, block.repeat(2));
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
