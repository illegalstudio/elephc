//! Purpose:
//! End-to-end tests of `array` and `iterable` returns and `iterable` parameters receiving a
//! `mixed` value (issue #1962).
//!
//! Called from:
//! - `cargo test --test codegen_tests_data types::mixed_container_boundaries`.
//!
//! Key details:
//! - Expected output was produced by PHP 8.5.
//! - By-value `array` parameters are covered by `mixed_array_param_boundaries`.

use super::*;

/// An `array`, `?array` or `array|ArrayObject` return of a function, method, static method or
/// arrow function accepts a packed or hash array held in a `mixed` value and refuses the rest.
#[test]
fn test_mixed_values_return_through_array_types() {
    let out = compile_and_run(
        r#"<?php
class Conf {
    public function __construct(private mixed $v) {}
    public function all(): array { return $this->v; }
    public static function of(mixed $v): ?array { return $v; }
    public function either(): array|ArrayObject { return $this->v; }
}
function relay(mixed $value): array { return $value; }
function decode(string $json): array { return json_decode($json, true); }
function attempt(mixed $v): void {
    try { echo count(relay($v)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo json_encode((new Conf($v))->all()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { $r = Conf::of($v); echo $r === null ? "null" : count($r), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { echo count((new Conf($v))->either()), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
attempt([1, 2, 3]);
attempt(["a" => 1, "b" => [2]]);
attempt("text");
attempt(null);
attempt(4);
attempt(new ArrayObject([1]));
echo decode('{"x":[1,2]}')["x"][1], "\n";
try { decode('"scalar"'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$f = fn(mixed $v): array => $v;
echo $f([5, 6])[1], "\n";
try { $f(1); } catch (TypeError $e) { echo "arrow refused\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"3
[1,2,3]
3
3
2
{"a":1,"b":[2]}
2
2
relay(): Return value must be of type array, string returned
Conf::all(): Return value must be of type array, string returned
Conf::of(): Return value must be of type ?array, string returned
Conf::either(): Return value must be of type ArrayObject|array, string returned
relay(): Return value must be of type array, null returned
Conf::all(): Return value must be of type array, null returned
null
Conf::either(): Return value must be of type ArrayObject|array, null returned
relay(): Return value must be of type array, int returned
Conf::all(): Return value must be of type array, int returned
Conf::of(): Return value must be of type ?array, int returned
Conf::either(): Return value must be of type ArrayObject|array, int returned
relay(): Return value must be of type array, ArrayObject returned
Conf::all(): Return value must be of type array, ArrayObject returned
Conf::of(): Return value must be of type ?array, ArrayObject returned
1
2
decode(): Return value must be of type array, string returned
6
arrow refused
"#,
    );
}

/// An `iterable` or `?iterable` parameter accepts an array, an `Iterator`, an
/// `IteratorAggregate` and a generator held in a `mixed` value, positional, named or unpacked,
/// and refuses every other value with PHP's `Traversable|array` spelling.
#[test]
fn test_mixed_values_reach_iterable_parameters() {
    let out = compile_and_run(
        r#"<?php
class Agg implements IteratorAggregate { public function getIterator(): Iterator { return new ArrayIterator(["agg" => 1]); } }
class W {
    public function walk(iterable $i): string { $o = ""; foreach ($i as $k => $v) { $o .= $k . "=" . $v . ","; } return $o; }
    public static function maybe(?iterable $i): string { return $i === null ? "null" : (new self())->walk($i); }
}
function each(iterable $items): string { $o = ""; foreach ($items as $k => $v) { $o .= $k . ":" . $v . ","; } return $o; }
function gen(): Generator { yield "g" => 1; yield "h" => 2; }
function attempt(mixed $v): void {
    try { echo each($v), "\n"; } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
    try { echo W::maybe($v), "\n"; } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
}
attempt([1, 2]);
attempt(["a" => "x"]);
attempt(new ArrayIterator([7]));
attempt(new Agg());
attempt(null);
attempt("text");
attempt(1.5);
attempt(new stdClass());
echo each(json_decode("[3,4]", true)), "\n";
function relayGen(mixed $v): string { return each(items: $v); }
echo relayGen(gen()), "\n";
function spread(mixed $v): string { return each(...[$v]); }
echo spread(["s"]), "\n";
try { spread(3); } catch (TypeError $e) { echo "spread refused\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"0:1,1:2,
0=1,1=2,
a:x,
a=x,
0:7,
0=7,
agg:1,
agg=1,
each(): Argument #1 ($items) must be of type Traversable|array, null given
null
each(): Argument #1 ($items) must be of type Traversable|array, string given
W::maybe(): Argument #1 ($i) must be of type Traversable|array|null, string given
each(): Argument #1 ($items) must be of type Traversable|array, float given
W::maybe(): Argument #1 ($i) must be of type Traversable|array|null, float given
each(): Argument #1 ($items) must be of type Traversable|array, stdClass given
W::maybe(): Argument #1 ($i) must be of type Traversable|array|null, stdClass given
0:3,1:4,
g:1,h:2,
0:s,
spread refused
"#,
    );
}

/// The optimizer keeps a call whose only effect is the `array` or `iterable` check, and the
/// `catch` that observes it; an `iterable` return yields a value `foreach` can walk.
#[test]
fn test_container_checks_survive_the_optimizer() {
    let out = compile_and_run(
        r#"<?php
function arr(mixed $v): array { return $v; }
function it(mixed $v): iterable { return $v; }
function sink(iterable $i): int { return 1; }
function run(mixed $m): void {
    try { arr($m); echo "kept array\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { sink($m); echo "kept iterable\n"; } catch (TypeError $e) { echo "caught sink\n"; }
    try { it($m); echo "kept return\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
run(3);
run([1]);
foreach (it(["k" => "v"]) as $k => $v) { echo $k, $v, "\n"; }
foreach (it(new ArrayIterator([8])) as $k => $v) { echo $k, $v, "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"arr(): Return value must be of type array, int returned
caught sink
it(): Return value must be of type Traversable|array, int returned
kept array
kept iterable
kept return
kv
08
"#,
    );
}

/// A returned array shares storage until written, whichever layout it has, and temporaries,
/// refused ones included, are released exactly once.
#[test]
fn test_mixed_array_return_keeps_copy_on_write_and_owners() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "drop ", $this->n, "\n"; } }
function m(mixed $v): mixed { return $v; }
function relay(mixed $value): array { return $value; }
function temp(int $n): mixed { return ["d" => new D("t" . $n), "n" => $n]; }
function direct(int $n): array { return temp($n); }
function refuse(): array { return m(new D("refused")); }
function go(): void {
    $src = [1, 2, 3];
    $copy = relay($src);
    $copy[] = 4;
    $copy[0] = 9;
    echo implode(",", $src), " ", implode(",", $copy), "\n";
    $hash = ["a" => 1];
    $other = relay($hash);
    $other["b"] = 2;
    unset($other["a"]);
    echo json_encode($hash), " ", json_encode($other), "\n";
    $t = direct(1);
    $u = $t;
    unset($t);
    echo $u["n"], " ", $u["d"]->n, "\n";
    unset($u);
    echo "gone\n";
    try { refuse(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    foreach (relay(m([new D("e")])) as $d) { echo $d->n, "\n"; }
    unset($d);
}
go();
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"1,2,3 9,2,3,4
{"a":1} {"b":2}
1 t1
drop t1
gone
drop refused
refuse(): Return value must be of type array, D returned
e
drop e
end
"#,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Accepted and refused `iterable` arguments are released exactly once.
#[test]
fn test_mixed_iterable_parameter_balances_ownership() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "drop ", $this->n, "\n"; } }
function m(mixed $v): mixed { return $v; }
function mk(string $n): mixed { return [new D($n), 2]; }
function n(iterable $i): int { $c = 0; foreach ($i as $x) { $c++; } return $c; }
function go(): void {
    echo n(mk("a")), "\n";
    echo n(m(new ArrayIterator([1, 2, 3]))), "\n";
    try { n(m(new D("b"))); } catch (TypeError) { echo "refused\n"; }
    $kept = mk("c");
    echo n($kept), "\n";
    unset($kept);
    echo "end\n";
}
go();
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        r#"drop a
2
3
drop b
refused
2
drop c
end
"#,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An element of an array unpacked at run time is checked and unboxed once when it binds an
/// `iterable` parameter.
#[test]
fn test_iterable_parameter_checks_dynamically_unpacked_elements() {
    let out = compile_and_run(
        r#"<?php
function each(iterable $items, string $sep): string { $o = ""; foreach ($items as $v) { $o .= $v . $sep; } return $o; }
function relay(array $args): string { return each(...$args); }
function attempt(array $args): void {
    try { echo relay($args), "\n"; } catch (TypeError $e) { echo explode(", called in", $e->getMessage())[0], "\n"; }
}
attempt([[1, 2], ","]);
attempt([new ArrayIterator([3, 4]), ";"]);
attempt(["sep" => "|", "items" => ["k" => 5]]);
attempt(["text", ","]);
attempt([null, ","]);
"#,
    );
    assert_eq!(
        out,
        r#"1,2,
3;4;
5|
each(): Argument #1 ($items) must be of type Traversable|array, string given
each(): Argument #1 ($items) must be of type Traversable|array, null given
"#,
    );
}

/// A guarded `?array` local rewritten through a reference no longer proves an array, so
/// returning it as `array` throws instead of handing out the replaced value.
#[test]
fn test_array_return_checks_a_local_rewritten_by_reference() {
    let out = compile_and_run(
        r#"<?php
function replaceValue(mixed &$a): void { $a = null; }
function retyped(?array $a): array { if ($a === null) return []; sort($a); @settype($a, 'string'); return $a; }
function replaced(?array $a): array { if ($a === null) return []; sort($a); replaceValue($a); return $a; }
foreach ([retyped(...), replaced(...)] as $f) {
    echo count($f(null)), "\n";
    try { $f(["b", "a"]); echo "returned\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        r#"0
retyped(): Return value must be of type array, string returned
0
replaced(): Return value must be of type array, null returned
"#,
    );
}

/// A boxed element popped from an untyped array returns through `array` when it is one, and
/// throws when it is not; the returned hash is the caller's own copy.
#[test]
fn test_popped_element_returns_through_an_array_type() {
    let out = compile_and_run(
        r#"<?php
function bad(array $a): array { return array_pop($a); }
function last(array $a): array { return array_pop($a); }
try { bad([1, 2]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$r = last([[1, 2], [3, 4]]); echo $r[0], $r[1], count($r), "\n";
$h = last([["a" => 1, "b" => "x"]]); $h["c"] = 3; echo json_encode($h), "\n";
"#,
    );
    assert_eq!(out, "bad(): Return value must be of type array, int returned\n342\n{\"a\":1,\"b\":\"x\",\"c\":3}\n");
}

/// A by-reference function checks the value its cell holds, from a variable or a property, and
/// still hands out the cell of an accepted array.
#[test]
fn test_reference_returns_check_mixed_values() {
    let out = compile_and_run(
        r#"<?php
class C { public mixed $p = 'str'; public $u = 5; public ?array $n = null;
 public function &g(): array { return $this->p; } public mixed $u2 = 5; public function &h(): ?iterable { return $this->u2; } public function &k(): array|Countable { return $this->p; }
 public static function &s(mixed $v): array { return $v; } }
function &it(mixed $v): ?iterable { return $v; } function &un(mixed $v): array|Countable|null { return $v; } function &ob(?object $v): array|Countable|null { return $v; }
function &fin(mixed $v): array { try { return $v; } finally { echo '[f]'; } }
function &ref(mixed &$v): array { return $v; }
function t(callable $f): void { try { $r = $f(); echo gettype($r), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
$c = new C;
t(fn() => $c->g()); t(fn() => $c->h()); t(fn() => $c->k()); t(fn() => C::s('x')); t(fn() => C::s([1]));
t(fn() => it(4)); t(fn() => it(null)); t(fn() => un('q')); t(fn() => un(new ArrayObject)); t(fn() => ob(new stdClass)); t(fn() => fin(3)); t(fn() => fin([3]));
function viaref(mixed $v): void { try { $r = &ref($v); echo gettype($r), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } } viaref('z'); viaref([1]);
$cl = function &(mixed $v): array { return $v; }; try { $cl(1); } catch (TypeError $e) { echo strstr($e->getMessage(), 'Return'), "\n"; } t(fn() => $cl([1]));
$c->p = [1]; $q = &$c->g(); $q[] = 2; echo count($c->p), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"C::g(): Return value must be of type array, string returned
C::h(): Return value must be of type Traversable|array|null, int returned
C::k(): Return value must be of type Countable|array, string returned
C::s(): Return value must be of type array, string returned
array
it(): Return value must be of type Traversable|array|null, int returned
NULL
un(): Return value must be of type Countable|array|null, string returned
object
ob(): Return value must be of type Countable|array|null, stdClass returned
[f]fin(): Return value must be of type array, int returned
[f]array
ref(): Return value must be of type array, string returned
array
Return value must be of type array, int returned
array
2
"#,
    );
}

/// An `object|null` or `callable` value refused by an `array`, `iterable` or `Closure|array` union
/// return throws into the surrounding catch even when the result is unused.
#[test]
fn test_discarded_union_container_returns_keep_their_type_error() {
    let out = compile_and_run(
        r#"<?php
class Foo {} class Bar {}
function f1(?object $o): array|Foo|null { return $o; }
function f2(callable $c): Closure|array { return $c; }
function f3(?callable $c): Closure|array|null { return $c; }
function f4(?object $o): ?iterable { return $o; }
function f5(callable|array|null $c): Closure|array|null { return $c; }
class M { static function s(?object $o): array|Foo|null { return $o; } function i(?object $o): iterable|Foo|null { return $o; } }
try { f1(new Bar); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { f2('strlen'); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { f3('strlen'); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { f4(new Bar); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { f5('strlen'); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { M::s(new Bar); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { (new M)->i(new Bar); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
try { (fn(?object $o): array|Foo|null => $o)(new Bar); echo 'no'; } catch (TypeError) { echo 'caught'; } echo "\n";
function loc(?object $o): int { try { return in($o); } catch (TypeError) { return -1; } } function in(?object $o): int { try { f1($o); } finally { echo '.'; } return 1; }
echo loc(new Bar), loc(null), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"caught
caught
caught
caught
caught
caught
caught
caught
.-1.1
"#,
    );
}

/// The declared `iterable` of a generator describes the generator, not the value it returns.
#[test]
fn test_generator_return_value_is_not_checked_against_its_iterable_type() {
    let out = compile_and_run(
        r#"<?php
function g(mixed $v): iterable { yield 1; return $v; }
function h(mixed $v): Generator { yield 2; return $v; }
function k(Closure $f): iterable { yield $f(); }
$g = g(5); foreach ($g as $x) echo $x; echo $g->getReturn(), "\n";
$h = h('r'); foreach ($h as $x) echo $x; echo $h->getReturn(), "\n";
function t(callable $c) { try { $g = k($c); echo "made"; foreach ($g as $x) echo $x; } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; } echo "\n"; }
t('strlen'); t(fn() => 7);
"#,
    );
    assert_eq!(
        out,
        r#"15
2r
k(): Argument #1 ($f) must be of type Closure, string given
made7
"#,
    );
}

/// An `iterable` interface parameter checks the implementation that runs. Its raw slot holds only
/// arrays, `null` and objects, so a wider implementation gets those, and a scalar, a string or a
/// closure throws instead of arriving as `null` (PHP passes the ones the implementation accepts).
#[test]
fn test_interface_iterable_parameter_checks_the_selected_implementation() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Foo {}
interface I { function on(iterable $f); }
class M implements I { function on(mixed $f) { echo 'M ', gettype($f); } }
class U implements I { function on(iterable|int $f) { echo 'U ', gettype($f); } }
class N implements I { function on(?iterable $f) { echo 'N ', gettype($f); } }
class S implements I { function on(iterable $f) { echo 'S ', gettype($f); } }
function go(I $i, mixed $v) {
    try { $i->on($v); } catch (TypeError $e) { echo explode(', called', $e->getMessage())[0]; }
    echo "\n";
}
foreach ([null, new Foo(), [1], 42, 1.5, true, "heyyou", fn() => 1] as $v) {
    go(new M(), $v); go(new U(), $v); go(new N(), $v); go(new S(), $v);
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"M NULL
U::on(): Argument #1 ($f) must be of type Traversable|array|int, null given
N NULL
S::on(): Argument #1 ($f) must be of type Traversable|array, null given
M object
U::on(): Argument #1 ($f) must be of type Traversable|array|int, Foo given
N::on(): Argument #1 ($f) must be of type Traversable|array|null, Foo given
S::on(): Argument #1 ($f) must be of type Traversable|array, Foo given
M array
U array
N array
S array
I::on(): Argument #1 ($f) must be of type Traversable|array, int given
I::on(): Argument #1 ($f) must be of type Traversable|array, int given
N::on(): Argument #1 ($f) must be of type Traversable|array|null, int given
S::on(): Argument #1 ($f) must be of type Traversable|array, int given
I::on(): Argument #1 ($f) must be of type Traversable|array, float given
I::on(): Argument #1 ($f) must be of type Traversable|array, float given
N::on(): Argument #1 ($f) must be of type Traversable|array|null, float given
S::on(): Argument #1 ($f) must be of type Traversable|array, float given
I::on(): Argument #1 ($f) must be of type Traversable|array, true given
I::on(): Argument #1 ($f) must be of type Traversable|array, true given
N::on(): Argument #1 ($f) must be of type Traversable|array|null, true given
S::on(): Argument #1 ($f) must be of type Traversable|array, true given
I::on(): Argument #1 ($f) must be of type Traversable|array, string given
I::on(): Argument #1 ($f) must be of type Traversable|array, string given
N::on(): Argument #1 ($f) must be of type Traversable|array|null, string given
S::on(): Argument #1 ($f) must be of type Traversable|array, string given
I::on(): Argument #1 ($f) must be of type Traversable|array, Closure given
I::on(): Argument #1 ($f) must be of type Traversable|array, Closure given
N::on(): Argument #1 ($f) must be of type Traversable|array|null, Closure given
S::on(): Argument #1 ($f) must be of type Traversable|array, Closure given
"#,
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
