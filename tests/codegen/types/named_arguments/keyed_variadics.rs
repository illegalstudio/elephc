//! Purpose:
//! Verifies that a variadic collector filled with string keys is an ordinary PHP array in its
//! body: `count()`, indexing, `foreach`, builtins and unpacking it again.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - String keys reach a collector through unknown named arguments and through unpacked arrays.
//!   Every fixture runs under heap debug and must end with a clean leak summary.
//! - One compiled body serves its positional and keyed calls, so fixtures mix both.
//! - Expected output was checked against the PHP interpreter.

use crate::support::*;

/// Runs `source` under heap debug and checks its stdout and that the heap ends clean.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `count()` and indexing accept a function's collector for named, unpacked and positional calls.
#[test]
fn test_keyed_variadic_function_counts_and_indexes() {
    assert_clean_output(
        r#"<?php
function n(...$r) { return count($r) . ($r["k"] ?? "-") . json_encode($r) . ";"; }
$h = ["k" => 5, "j" => "t"];
echo n(k: 1, j: "s"), n(...$h), n(...["k" => 2]), n(7, k: 3), n(8, 9), n();
"#,
        r#"21{"k":1,"j":"s"};25{"k":5,"j":"t"};12{"k":2};23{"0":7,"k":3};2-[8,9];0-[];"#,
    );
}

/// Instance, static, inherited, overridden and interface methods and constructors collect names.
#[test]
fn test_keyed_variadic_methods_count_and_index() {
    assert_clean_output(
        r#"<?php
interface Shape { function f(...$r); }
class C implements Shape {
    private string $seen;
    function __construct(...$r) { $this->seen = count($r) . implode(",", array_keys($r)); }
    function f(...$r) { return $this->seen . "C" . count($r) . $r["k"]; }
    static function s(...$r) { return "S" . count($r) . $r["k"]; }
}
class D extends C {
    function f(...$r) { return "D" . count($r) . $r["k"] . parent::f(...$r); }
}
function viaInterface(Shape $s) { return $s->f(k: 3, z: 0); }
echo (new C(a: 1, b: 2))->f(k: 1, j: "s"), "|", C::s(k: "v"), "|", (new D)->f(...["k" => 2]), "|";
echo viaInterface(new C), viaInterface(new D(5)), "\n";
"#,
        "2a,bC21|S1v|D120C12|0C23D2310C23\n",
    );
}

/// A typed collector keeps string keys and still converts each element to its declared type.
#[test]
fn test_keyed_typed_variadic_converts_elements() {
    assert_clean_output(
        r#"<?php
function i(int ...$r) { var_dump(count($r), $r["k"]); }
function f(float ...$r) { foreach ($r as $k => $v) { echo $k, ":"; var_dump($v); } }
function n(?float ...$r) { var_dump($r["b"], $r["a"]); }
class C { function s(string $head, string ...$r) { return $head . count($r) . $r["k"]; } }
$h = ["k" => 3, "j" => 4];
i(k: 1, j: 2); i(...$h); f(1, k: 2); f(...$h); n(a: 1, b: null);
echo (new C)->s("x", k: "y"), (new C)->s(...["head" => "h", "k" => "z"]);
"#,
        "int(2)\nint(1)\nint(2)\nint(3)\n0:float(1)\nk:float(2)\nk:float(3)\nj:float(4)\n\
         NULL\nfloat(1)\nx1yh1z",
    );
}

/// A value of the wrong type for a typed collector is refused with PHP's `TypeError`.
#[test]
fn test_keyed_typed_variadic_refuses_wrong_element() {
    assert_clean_output(
        r#"<?php
function n(int ...$r) { return count($r); }
$h = $argc > 0 ? ["k" => "abc", "j" => 2] : ["k" => 1];
try { echo n(...$h); } catch (TypeError $e) {
    echo str_contains($e->getMessage(), "must be of type int, string given") ? "refused" : "other";
}
"#,
        "refused",
    );
}

/// A collector is unpacked again with its keys, into functions, methods and array literals.
#[test]
fn test_keyed_variadic_respreads() {
    assert_clean_output(
        r#"<?php
function in(...$r) { return count($r) . json_encode($r); }
function pick(int $x, int ...$r) { return $x . in(...$r); }
function out(...$r) { return in(...$r) . in(0, ...$r) . in(...$r, z: 9) . json_encode([...$r, "e" => 1]); }
class M {
    function i(...$r) { return self::s(...$r) . $this->j(...$r); }
    static function s(int $x, int ...$r) { return $x + array_sum($r); }
    function j(...$r) { return "j" . count($r); }
}
echo out(a: 1, b: "t"), "\n", out(5), "\n", pick(...["x" => 1, "y" => 2]), "\n";
echo (new M)->i(1, 2), (new M)->i(x: 4, y: 5), "\n";
"#,
        concat!(
            r#"2{"a":1,"b":"t"}3{"0":0,"a":1,"b":"t"}3{"a":1,"b":"t","z":9}{"a":1,"b":"t","e":1}"#, "\n",
            r#"1[5]2[0,5]2{"0":5,"z":9}{"0":5,"e":1}"#, "\n",
            "11{\"y\":2}\n",
            "3j29j2\n",
        ),
    );
}

/// Several unpacks and named arguments bind regular parameters first, then the collector.
#[test]
fn test_keyed_variadic_binds_mixed_unpacks_in_order() {
    assert_clean_output(
        r#"<?php
function o($a, $b = "B", ...$r) { return json_encode([$a, $b, $r]); }
$l = [7, 8, 9]; $h = ["b" => 1, "z" => 2];
echo o(...$l, ...["q" => 1]), o(1, ...$h), o(...$l, zz: "n"), o(...$h, a: 0), "\n";
try { echo o(1, ...$h, z: 3); } catch (Error $e) { echo $e->getMessage(); }
"#,
        concat!(
            r#"[7,8,{"0":9,"q":1}][1,1,{"z":2}][7,8,{"0":9,"zz":"n"}][0,1,{"z":2}]"#, "\n",
            "Named parameter $z overwrites previous argument",
        ),
    );
}

/// Builtins that need list storage see a keyed collector as a hash, and mutating it leaves the
/// caller's array alone.
#[test]
fn test_keyed_variadic_works_with_array_builtins() {
    assert_clean_output(
        r#"<?php
function b(...$r) {
    ksort($r);
    $out = json_encode($r) . max($r) . json_encode(array_map(fn($v) => $v * 2, $r));
    $out .= json_encode(array_merge($r, ["m" => 0])) . json_encode(array_slice($r, 1)) . array_pop($r);
    foreach ($r as &$v) { $v++; }
    unset($v);
    $r[] = 9;
    return $out . json_encode($r) . "\n";
}
class C { function m(int ...$r) { sort($r); return json_encode($r); } }
$h = ["z" => 3, "a" => 7];
echo b(...$h), b(4, 6), json_encode($h), (new C)->m(...$h), (new C)->m(2, 1);
"#,
        concat!(
            r#"{"a":7,"z":3}7{"a":14,"z":6}{"a":7,"z":3,"m":0}{"z":3}3{"a":8,"0":9}"#, "\n",
            r#"[4,6]6[8,12]{"0":4,"1":6,"m":0}[6]6[5,9]"#, "\n",
            r#"{"z":3,"a":7}[3,7][1,2]"#,
        ),
    );
}

/// A recursive call is the only keyed one, so the body is checked again after it is found, and
/// a generator body reads its keyed collector too.
#[test]
fn test_keyed_variadic_recursion_and_generator() {
    assert_clean_output(
        r#"<?php
function r(...$x) { if (count($x) < 2) { return r(a: 1, b: 2); } return max($x) . json_encode($x); }
function g(...$x) { foreach ($x as $k => $v) { yield $k => $v; } }
echo r(1), "\n";
foreach (g(a: 1, b: "t") as $k => $v) { echo $k, "=", $v, ";"; }
"#,
        "2{\"a\":1,\"b\":2}\na=1;b=t;",
    );
}

/// A keyed call of one collector does not take key-preserving sorts from a positional-only one.
#[test]
fn test_positional_variadic_keeps_list_builtins() {
    assert_clean_output(
        r#"<?php
function keyed(...$r) { return count($r); }
class M {
    function a(...$r) { asort($r); return json_encode($r); }
    function f(array $x) { return $this->a(...$x); }
}
echo keyed(k: 1), (new M)->a(3, 1), (new M)->f([2, 1]);
"#,
        r#"1{"1":1,"0":3}{"1":1,"0":2}"#,
    );
}

/// Interface and overridden calls reach an implementation that also counts its arguments, whose
/// frame has a hidden parameter the caller's signature does not.
#[test]
fn test_keyed_variadic_dispatches_to_argument_counting_bodies() {
    assert_clean_output(
        r#"<?php
interface U { public function f(int $x, ...$rest); }
class X implements U { public function f(int $x, ...$rest) { return func_num_args() . ":" . json_encode($rest); } }
class Y implements U { public function f(int $x, ...$rest) { return count($rest) . json_encode($rest); } }
function go(U $u) { return $u->f(1, k: 2) . $u->f(1, 2, 3) . $u->f(...[1, 2]); }
echo go(new X), go(new Y), "\n";
class B { function f(int $x, int ...$r) { return count($r) . max($r); } }
class D extends B { function f(int $x, int ...$r) { return func_num_args() . json_encode($r); } }
function gb(B $b) { return $b->f(1, k: 2) . $b->f(1, 2, 3); }
echo gb(new B), gb(new D);
"#,
        concat!(
            r#"1:{"k":2}3:[2,3]2:[2]1{"k":2}2[2,3]1[2]"#, "\n",
            r#"12231{"k":2}3[2,3]"#,
        ),
    );
}

/// Elements unpacked at run time into a nullable or union variadic are checked and converted to
/// the member PHP picks, and a value no member accepts throws.
#[test]
fn test_keyed_variadic_converts_union_elements() {
    assert_clean_output(
        r##"<?php
class H { function __toString(): string { return "h"; } }
function nf(?float ...$r) { return $r; }
function is(int|string ...$r) { return $r; }
function num(int|float ...$r) { return $r; }
function ib(int|bool ...$r) { return $r; }
function show(array $r) { foreach ($r as $k => $v) { echo $k, ":", gettype($v), ":", json_encode($v), " "; } }
$cases = [1, 2.0, "12", "1.5", "7x", true, null, [1], new H];
foreach ($cases as $v) {
    $o = ["k" => $v];
    try { show(nf(...$o)); } catch (TypeError $e) { echo "nf "; }
    if ($v !== "1.5") { try { show(is(...$o)); } catch (TypeError $e) { echo "is "; } }
    try { show(num(...$o)); } catch (TypeError $e) { echo "num "; }
    if ($v !== "1.5") { try { show(ib(...$o)); } catch (TypeError $e) { echo "ib "; } }
    echo "|\n";
}
"##,
        r##"k:double:1 k:integer:1 k:integer:1 k:integer:1 |
k:double:2 k:integer:2 k:double:2 k:integer:2 |
k:double:12 k:string:"12" k:integer:12 k:integer:12 |
k:double:1.5 k:double:1.5 |
nf k:string:"7x" num k:boolean:true |
k:double:1 k:integer:1 k:integer:1 k:boolean:true |
k:NULL:null is num ib |
nf is num ib |
nf k:string:"h" num ib |
"##,
    );
}

/// Collected arguments are checked after every argument is evaluated and every regular parameter
/// is bound, and a refusal reports the argument number PHP reports.
#[test]
fn test_keyed_variadic_checks_elements_after_regular_parameters() {
    assert_clean_output(
        r##"<?php
class H { function __toString(): string { echo "[str]"; return "h"; } }
function mx(mixed $x): mixed { return $x; }
function say(string $s, mixed $v): mixed { echo $s; return $v; }
function f(string $head, int ...$r) { return $head . json_encode($r); }
class M {
    function __construct(string $head = "", int ...$r) { echo $head, count($r); }
    function m(string $head, int ...$r) { return $head . count($r); }
}
$bad = $argc > 0 ? ["k" => "bad"] : ["k" => "x"];
$tail = $argc > 0 ? [1, 2, "bad", "k" => 4] : [1];
$both = $argc > 0 ? [[1], "k" => "bad"] : [[2]];
$m = new M;
function part(TypeError $e) { $at = strpos($e->getMessage(), ", called"); echo substr($e->getMessage(), 0, $at === false ? 0 : $at), "\n"; }
echo f(mx(new H), ...["k" => 5, "l" => 6]), "\n";
try { f(mx(new H), ...$bad); } catch (TypeError $e) { part($e); }
try { $m->m(mx(new H), ...$bad); } catch (TypeError $e) { part($e); }
try { new M(mx(new H), ...$bad); } catch (TypeError $e) { part($e); }
try { f(mx(new H), a: mx("bad"), b: say("late", 1)); } catch (TypeError $e) { part($e); }
try { f("a", 1, 2, k: 3, l: mx("bad")); } catch (TypeError $e) { part($e); }
try { f("a", ...$tail); } catch (TypeError $e) { part($e); }
try { f(...$both); } catch (TypeError $e) { part($e); }
"##,
        r##"0[str]h{"k":5,"l":6}
[str]f(): Argument #2 must be of type int, string given
[str]M::m(): Argument #2 must be of type int, string given
[str]M::__construct(): Argument #2 must be of type int, string given
late[str]f(): Argument #2 must be of type int, string given
f(): Argument #4 must be of type int, string given
f(): Argument #4 must be of type int, string given
f(): Argument #1 ($head) must be of type string, array given
"##,
    );
}

/// A callee that throws releases the container of its by-reference variadic, and the caller's
/// variables keep what was written through it.
#[test]
fn test_by_ref_variadic_collector_is_released_when_the_callee_throws() {
    assert_clean_output(
        r#"<?php
class N {}
function typed(N &...$n) { throw new Exception("typed"); }
function write(&...$n) { $n[0] = 2; $n[1] .= "z"; throw new Exception("write"); }
class M { function m(int $x, &...$n) { $n[0]++; throw new Exception("method"); } }
$n = $argc > 0 ? new N : new N;
$i = 1; $s = "s" . $argc;
try { typed($n); } catch (Exception $e) { echo $e->getMessage(), "|"; }
try { write($i, $s); } catch (Exception $e) { echo $e->getMessage(), $i, $s, "|"; }
try { (new M)->m(1, $i); } catch (Exception $e) { echo $e->getMessage(), $i; }
"#,
        "typed|write2s1z|method3",
    );
}

/// `new static(...$args)` hands the unpacked elements, not the array, to a variadic constructor of
/// the called class, whether they are a list or have string keys. `new static(k: 3)` keeps `k`.
#[test]
fn test_keyed_variadic_late_bound_constructor_unpacks_elements() {
    assert_clean_output(
        r#"<?php
class S {
    public $v;
    function __construct(int ...$a) { $this->v = json_encode($a); }
    static function of(array $a) { return new static(...$a); }
    static function rest(int ...$a) { return new static(0, ...$a); }
}
class T extends S { function __construct(string $h, ...$r) { $this->v = $h . json_encode($r); } }
class U extends S { function __construct(int $q = 4) { $this->v = "u$q"; } }
echo S::of([1, 2])->v, S::of(["x" => 3])->v, S::of([])->v, "|";
echo T::of(["h", 2])->v, T::of(["h" => "z", "k" => 2])->v, "|", U::of([7])->v, U::of([])->v, "|";
echo S::rest(1, 2)->v, S::rest(k: 3)->v, T::rest(5)->v, get_class(T::rest(5)), "|";
try { S::of(["abc"]); } catch (TypeError $e) { echo get_class($e), "|"; }
try { T::of([]); } catch (ArgumentCountError $e) { echo get_class($e); }
class N {
    public $v;
    function __construct(int ...$a) { $this->v = json_encode($a); }
    static function named() { return new static(4, k: 3); }
}
class O extends N { function __construct(string $h, ...$r) { $this->v = $h . json_encode($r); } }
class P extends N {}
echo "|", N::named()->v, O::named()->v, P::named()->v;
"#,
        r#"[1,2]{"x":3}[]|h[2]z{"k":2}|u7u4|[0,1,2]{"0":0,"k":3}0[5]T|TypeError|ArgumentCountError|{"0":4,"k":3}4{"k":3}{"0":4,"k":3}"#,
    );
}

/// The sorts and set operations that accept an exact `array` accept a keyed collector too.
#[test]
fn test_keyed_variadic_accepts_exact_array_sorts() {
    assert_clean_output(
        r#"<?php
function sorted(...$r) { asort($r); echo json_encode($r); arsort($r); echo json_encode($r); }
class M { function less(...$r) { return json_encode(array_diff($r, [2])) . json_encode(array_intersect_key($r, ["k" => 1])); } }
sorted(2, k: 3, j: 1);
echo (new M)->less(2, k: 3, j: 1);
"#,
        r#"{"j":1,"0":2,"k":3}{"k":3,"0":2,"j":1}{"k":3,"j":1}{"k":3}"#,
    );
}

/// String keys reach only the constructor a `new` or `parent::__construct()` runs: the parent's
/// and the sibling's own constructors keep their lists, and `$object->__construct()` still
/// dispatches to each of them.
#[test]
fn test_keyed_variadic_constructor_leaves_other_constructors_alone() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Base {
    public string $v = "";
    function __construct(int ...$r) { $this->v = "B" . json_encode(array_unique($r)); }
}
class Own extends Base { function __construct(...$r) { $this->v = "O" . json_encode($r); } }
class Twin extends Base { function __construct(int ...$r) { $this->v = "T" . json_encode($r); } }
class Sub extends Twin {}
class Root { public string $v = ""; function __construct(int ...$r) { $this->v = "R" . json_encode($r); } }
class Fwd extends Root { function __construct(...$r) { parent::__construct(...$r, z: 9); } }
class Side extends Root { function __construct(int ...$r) { $this->v = "S" . json_encode(array_unique($r)); } }
function again(Base $b) { $b->__construct(4, 5); return $b->v; }
echo (new Base(1, 1))->v, (new Own(k: 2))->v, (new Sub(j: 3))->v, (new Twin(6))->v, "\n";
echo again(new Base(1)), again(new Own(k: 1)), again(new Twin(k: 1)), again(new Sub), "\n";
echo (new Fwd(1, k: 2))->v, (new Fwd(7))->v, (new Side(8, 8))->v;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "B[1]O{\"k\":2}T{\"j\":3}T[6]\n",
            "B[4,5]O[4,5]T[4,5]T[4,5]\n",
            "R{\"0\":1,\"k\":2,\"z\":9}R{\"0\":7,\"z\":9}S[8]",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
