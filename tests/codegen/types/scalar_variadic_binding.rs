//! Purpose:
//! End-to-end coverage for binding runtime-typed arguments to variadic parameters: the check and
//! conversion of a declared scalar `T ...$r` or `?T ...$r`, and the element type an undeclared
//! `...$r` is given.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` stdout; `__FILE__` is replaced so the "called in"
//!   path is stable.
//! - Every fixture also has to leave a clean `--heap-debug` summary, refusals included.
//! - Values are routed through a `mixed` parameter so the checker cannot decide the binding.

use super::*;

/// Runs `source` with heap debugging and asserts its stdout and a leak-free exit.
fn assert_output_and_clean_heap(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` value handed straight to `string ...$r` is converted, or refused with PHP's message.
#[test]
fn test_mixed_argument_binds_to_string_variadic() {
    assert_output_and_clean_heap(
        r#"<?php
function h(string ...$r) { return json_encode($r); }
function k(mixed $a) { return h($a, "z"); }
echo k(5), "\n";
try { echo k([1]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"#,
        r#"["5","z"]
h(): Argument #1 must be of type string, array given, called in F on line 3
"#,
    );
}

/// Every scalar variadic converts or refuses each kind of runtime value as PHP does, and a
/// static `int` collected by `float ...$r` is stored as a float.
#[test]
fn test_mixed_arguments_bind_to_scalar_variadics_in_coercive_mode() {
    assert_output_and_clean_heap(
        r#"<?php
class Name { function __toString() { return "name"; } }
function hs(string ...$r) { return json_encode($r); }
function hi(int ...$r) { return json_encode($r); }
function hf(float ...$r) { $o = ""; foreach ($r as $v) { $o .= gettype($v) . $v . ","; } return $o; }
function hb(bool ...$r) { return json_encode($r); }
function go(int $w, mixed $a) {
    switch ($w) {
        case 0: return hs("p", $a);
        case 1: return hi($a, 7);
        case 2: return hf($a, 7.5, 2);
        case 3: return hb($a, true);
    }
    return "";
}
foreach (["p", 5, 2.0, true, null, [1], new Name, "12"] as $v) {
    for ($w = 0; $w < 4; $w++) {
        try { echo go($w, $v), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    }
}
"#,
        r#"["p","p"]
hi(): Argument #1 must be of type int, string given, called in F on line 10
hf(): Argument #1 must be of type float, string given, called in F on line 11
[true,true]
["p","5"]
[5,7]
double5,double7.5,double2,
[true,true]
["p","2"]
[2,7]
double2,double7.5,double2,
[true,true]
["p","1"]
[1,7]
double1,double7.5,double2,
[true,true]
hs(): Argument #2 must be of type string, null given, called in F on line 9
hi(): Argument #1 must be of type int, null given, called in F on line 10
hf(): Argument #1 must be of type float, null given, called in F on line 11
hb(): Argument #1 must be of type bool, null given, called in F on line 12
hs(): Argument #2 must be of type string, array given, called in F on line 9
hi(): Argument #1 must be of type int, array given, called in F on line 10
hf(): Argument #1 must be of type float, array given, called in F on line 11
hb(): Argument #1 must be of type bool, array given, called in F on line 12
["p","name"]
hi(): Argument #1 must be of type int, Name given, called in F on line 10
hf(): Argument #1 must be of type float, Name given, called in F on line 11
hb(): Argument #1 must be of type bool, Name given, called in F on line 12
["p","12"]
[12,7]
double12,double7.5,double2,
[true,true]
"#,
    );
}

/// Under `strict_types=1` only the exact scalar passes, plus an `int` for `float`.
#[test]
fn test_mixed_arguments_bind_to_scalar_variadics_in_strict_mode() {
    assert_output_and_clean_heap(
        r#"<?php
declare(strict_types=1);
function hs(string ...$r) { return json_encode($r); }
function hi(int ...$r) { return json_encode($r); }
function hf(float ...$r) { $o = ""; foreach ($r as $v) { $o .= gettype($v) . $v . ","; } return $o; }
function hb(bool ...$r) { return json_encode($r); }
function hn(?string ...$r) { return json_encode($r); }
function un(array $a) { return hn(...$a); }
function go(int $w, mixed $a) {
    switch ($w) {
        case 0: return hs("p", $a);
        case 1: return hi($a, 7);
        case 2: return hf($a, 7.5);
        case 3: return hb($a, true);
        case 4: return hn($a, null);
        case 5: return un(["q", $a]);
    }
    return "";
}
foreach (["p", 5, 2.5, true, null, [1]] as $v) {
    for ($w = 0; $w < 6; $w++) {
        try { echo go($w, $v), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    }
}
"#,
        r#"["p","p"]
hi(): Argument #1 must be of type int, string given, called in F on line 12
hf(): Argument #1 must be of type float, string given, called in F on line 13
hb(): Argument #1 must be of type bool, string given, called in F on line 14
["p",null]
["q","p"]
hs(): Argument #2 must be of type string, int given, called in F on line 11
[5,7]
double5,double7.5,
hb(): Argument #1 must be of type bool, int given, called in F on line 14
hn(): Argument #1 must be of type ?string, int given, called in F on line 15
hn(): Argument #2 must be of type ?string, int given, called in F on line 8
hs(): Argument #2 must be of type string, float given, called in F on line 11
hi(): Argument #1 must be of type int, float given, called in F on line 12
double2.5,double7.5,
hb(): Argument #1 must be of type bool, float given, called in F on line 14
hn(): Argument #1 must be of type ?string, float given, called in F on line 15
hn(): Argument #2 must be of type ?string, float given, called in F on line 8
hs(): Argument #2 must be of type string, true given, called in F on line 11
hi(): Argument #1 must be of type int, true given, called in F on line 12
hf(): Argument #1 must be of type float, true given, called in F on line 13
[true,true]
hn(): Argument #1 must be of type ?string, true given, called in F on line 15
hn(): Argument #2 must be of type ?string, true given, called in F on line 8
hs(): Argument #2 must be of type string, null given, called in F on line 11
hi(): Argument #1 must be of type int, null given, called in F on line 12
hf(): Argument #1 must be of type float, null given, called in F on line 13
hb(): Argument #1 must be of type bool, null given, called in F on line 14
[null,null]
["q",null]
hs(): Argument #2 must be of type string, array given, called in F on line 11
hi(): Argument #1 must be of type int, array given, called in F on line 12
hf(): Argument #1 must be of type float, array given, called in F on line 13
hb(): Argument #1 must be of type bool, array given, called in F on line 14
hn(): Argument #1 must be of type ?string, array given, called in F on line 15
hn(): Argument #2 must be of type ?string, array given, called in F on line 8
"#,
    );
}

/// Constructors, methods, overrides, late static binding, traits, `__invoke`, first-class
/// callables, named extras and `func_get_args()` bodies all bind through the same check.
#[test]
fn test_scalar_variadic_check_covers_every_callee_kind() {
    assert_output_and_clean_heap(
        r#"<?php
class Base {
    public string $v;
    function __construct(string ...$r) { $this->v = json_encode($r); }
    function m(int $x, string ...$r) { return $x . json_encode($r); }
    static function s(float ...$r) { return json_encode($r); }
    static function late(mixed $x) { return static::pick($x); }
    static function pick(int ...$r) { return "base" . json_encode($r); }
}
class Child extends Base {
    function m(int $x, string ...$r) { return "child" . $x . json_encode($r); }
    static function pick(int ...$r) { return "child" . json_encode($r); }
}
trait Adds { function t(bool ...$r) { return json_encode($r); } }
class User { use Adds; function __invoke(string ...$r) { return json_encode($r); } }
function reg(string $a, string ...$r) { return $a . json_encode($r); }
function all(string ...$r) { return json_encode(func_get_args()) . func_num_args() . json_encode($r); }
function go(int $w, mixed $a, Base $o) {
    switch ($w) {
        case 0: return (new Base("k", $a))->v;
        case 1: return $o->m(1, $a);
        case 2: return Base::s($a, 2);
        case 3: return Child::late($a);
        case 4: return (new User)->t($a);
        case 5: return (new User)($a);
        case 6: $f = reg(...); return $f("x", $a);
        case 7: return call_user_func('reg', "x", $a);
        case 8: return reg("x", b: $a, c: "q");
        case 9: return reg("n", ...[$a, "lit"]);
        case 10: return all($a, "1");
    }
    return "";
}
foreach ([5, [1]] as $v) {
    foreach ([new Base, new Child] as $o) {
        for ($w = 0; $w < 11; $w++) {
            try { echo $w, ":", go($w, $v, $o), "\n"; } catch (TypeError $e) { echo $w, "!", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
        }
    }
}
"#,
        r#"0:["k","5"]
1:1["5"]
2:[5,2]
3:child[5]
4:[true]
5:["5"]
6:x["5"]
7:x["5"]
8:x{"b":"5","c":"q"}
9:n["5","lit"]
10:["5","1"]2["5","1"]
0:["k","5"]
1:child1["5"]
2:[5,2]
3:child[5]
4:[true]
5:["5"]
6:x["5"]
7:x["5"]
8:x{"b":"5","c":"q"}
9:n["5","lit"]
10:["5","1"]2["5","1"]
0:0!Base::__construct(): Argument #2 must be of type string, array given, called in F on line 20
1:1!Base::m(): Argument #2 must be of type string, array given, called in F on line 21
2:2!Base::s(): Argument #1 must be of type float, array given, called in F on line 22
3:3!Child::pick(): Argument #1 must be of type int, array given, called in F on line 7
4:4!User::t(): Argument #1 must be of type bool, array given, called in F on line 24
5:5!User::__invoke(): Argument #1 must be of type string, array given, called in F on line 25
6:6!reg(): Argument #2 must be of type string, array given, called in F on line 26
7:7!reg(): Argument #2 must be of type string, array given, called in F on line 27
8:8!reg(): Argument #2 must be of type string, array given, called in F on line 28
9:9!reg(): Argument #2 must be of type string, array given, called in F on line 29
10:10!all(): Argument #1 must be of type string, array given, called in F on line 30
0:0!Base::__construct(): Argument #2 must be of type string, array given, called in F on line 20
1:1!Child::m(): Argument #2 must be of type string, array given, called in F on line 21
2:2!Base::s(): Argument #1 must be of type float, array given, called in F on line 22
3:3!Child::pick(): Argument #1 must be of type int, array given, called in F on line 7
4:4!User::t(): Argument #1 must be of type bool, array given, called in F on line 24
5:5!User::__invoke(): Argument #1 must be of type string, array given, called in F on line 25
6:6!reg(): Argument #2 must be of type string, array given, called in F on line 26
7:7!reg(): Argument #2 must be of type string, array given, called in F on line 27
8:8!reg(): Argument #2 must be of type string, array given, called in F on line 28
9:9!reg(): Argument #2 must be of type string, array given, called in F on line 29
10:10!all(): Argument #1 must be of type string, array given, called in F on line 30
"#,
    );
}

/// A closure's and an arrow function's declared variadic converts and refuses too.
#[test]
fn test_mixed_arguments_bind_to_closure_variadics() {
    assert_output_and_clean_heap(
        r#"<?php
function bind(mixed $a) {
    $f = function (string ...$r) { return json_encode($r); };
    $g = fn(int ...$r) => json_encode($r);
    return $f($a, "c") . $g($a);
}
foreach (["7", 5, [1]] as $v) {
    try { echo bind($v), "\n"; } catch (TypeError $e) { echo str_contains($e->getMessage(), "Argument #1 must be of type string, array given, called in") ? "refused" : "other", "\n"; }
}
"#,
        r#"["7","c"][7]
["5","c"][5]
refused
"#,
    );
}

/// Every argument is evaluated before the first check, the regular parameter is checked first,
/// and a refusal, a later throwing argument or a throwing `__toString()` releases all owners.
#[test]
fn test_variadic_check_runs_after_every_argument_and_releases_them() {
    assert_output_and_clean_heap(
        r#"<?php
class N {
    public $n;
    function __construct($n) { $this->n = $n; }
    function __toString() { echo "<str", $this->n, ">"; return "s" . $this->n; }
}
class Bad { function __toString(): string { throw new TypeError("bad"); } }
function reg(string $a, string ...$r) { return $a . "|" . json_encode($r); }
function vi(string ...$r) { return json_encode($r); }
function make($n) { echo "<make", $n, ">"; return new N($n); }
function id(mixed $m): mixed { return $m; }
function arr($n) { echo "<arr", $n, ">"; return [str_repeat("q", $n), $n]; }
function fail(): mixed { throw new TypeError("late"); }
function go(int $w, mixed $x) {
    switch ($w) {
        case 0: return reg(id(make(1)), id(make(2)), id(arr(3)), id(make(4)));
        case 1: return reg(id(arr(1)), id(arr(2)));
        case 2: return vi(id(make(1)), str_repeat("ab", 3), id(make(2)), $x);
        case 3: return vi(str_repeat("ab", 3), id($x), id(arr(2)));
        case 4: return reg(a: id(make(1)), k: id(make(2)), z: $x);
        case 5: return vi(k: str_repeat("ab", 3), z: id(arr(2)));
        case 6: return reg("x", ...["u", id(make(3)), $x]);
        case 7: return vi(id(make(9)), fail());
        case 8: return vi($x, id(make(5)), id(new Bad), $x);
    }
    return "";
}
foreach ([5, str_repeat("w", 4), [1, 2]] as $x) {
    for ($w = 0; $w < 9; $w++) {
        try { echo $w, ":", go($w, $x), "\n"; } catch (TypeError $e) { echo $w, "!", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    }
}
"#,
        r#"0:<make1><make2><arr3><make4><str1><str2>0!reg(): Argument #3 must be of type string, array given, called in F on line 16
1:<arr1><arr2>1!reg(): Argument #1 ($a) must be of type string, array given, called in F on line 17
2:<make1><make2><str1><str2>["s1","ababab","s2","5"]
3:<arr2>3!vi(): Argument #3 must be of type string, array given, called in F on line 19
4:<make1><make2><str1><str2>s1|{"k":"s2","z":"5"}
5:<arr2>5!vi(): Argument #1 must be of type string, array given, called in F on line 21
6:<make3><str3>x|["u","s3","5"]
7:<make9>7!late
8:<make5><str5>8!bad
0:<make1><make2><arr3><make4><str1><str2>0!reg(): Argument #3 must be of type string, array given, called in F on line 16
1:<arr1><arr2>1!reg(): Argument #1 ($a) must be of type string, array given, called in F on line 17
2:<make1><make2><str1><str2>["s1","ababab","s2","wwww"]
3:<arr2>3!vi(): Argument #3 must be of type string, array given, called in F on line 19
4:<make1><make2><str1><str2>s1|{"k":"s2","z":"wwww"}
5:<arr2>5!vi(): Argument #1 must be of type string, array given, called in F on line 21
6:<make3><str3>x|["u","s3","wwww"]
7:<make9>7!late
8:<make5><str5>8!bad
0:<make1><make2><arr3><make4><str1><str2>0!reg(): Argument #3 must be of type string, array given, called in F on line 16
1:<arr1><arr2>1!reg(): Argument #1 ($a) must be of type string, array given, called in F on line 17
2:<make1><make2><str1><str2>2!vi(): Argument #4 must be of type string, array given, called in F on line 18
3:<arr2>3!vi(): Argument #2 must be of type string, array given, called in F on line 19
4:<make1><make2><str1><str2>4!reg(): Argument #2 must be of type string, array given, called in F on line 20
5:<arr2>5!vi(): Argument #1 must be of type string, array given, called in F on line 21
6:<make3><str3>6!reg(): Argument #4 must be of type string, array given, called in F on line 22
7:<make9>7!late
8:<make5>8!vi(): Argument #1 must be of type string, array given, called in F on line 24
"#,
    );
}

/// The optimizer keeps the `catch` around a pure callee whose variadic can refuse a value.
#[test]
fn test_refused_variadic_argument_is_catchable_from_a_pure_callee() {
    assert_output_and_clean_heap(
        r#"<?php
function pure(string ...$r) { return 1; }
function t(mixed $x) { try { pure($x); return "bound"; } catch (TypeError $e) { return "caught"; } }
echo t([1]), t(1), t(null), "\n";
"#,
        r#"caughtboundcaught
"#,
    );
}

/// `?string` and `?bool` keep `null` and convert everything else, for direct arguments, for
/// extra named ones, and for a runtime array that is unpacked.
#[test]
fn test_nullable_string_and_bool_variadics_convert_direct_and_unpacked() {
    assert_output_and_clean_heap(
        r#"<?php
class Name { function __toString() { return "name"; } }
class Bad { function __toString(): string { throw new Exception("bad"); } }
class M { function s(?string ...$r) { return json_encode($r); } }
function ns(?string ...$r) { return json_encode($r); }
function nb(?bool ...$r) { return json_encode($r); }
function pre(int $a, ?string ...$r) { return $a . json_encode($r); }
function us(array $a) { return ns(...$a); }
function ub(array $a) { return nb(...$a); }
function go(int $w, mixed $x) {
    switch ($w) {
        case 0: return ns($x, null, "z");
        case 1: return nb(null, $x);
        case 2: return ns(k: $x);
        case 3: return us(["a", null, $x]);
        case 4: return ub([null, $x]);
        case 5: $l = [3, "b", $x]; return pre(...$l);
        case 6: $l = [$x]; return ns("first", ...$l);
        case 7: $l = [null, $x]; return (new M)->s(...$l);
    }
    return "";
}
foreach ([5, 1.5, true, null, "s", [1], new Name, new M, new Bad] as $x) {
    for ($w = 0; $w < 8; $w++) {
        try { echo $w, ":", go($w, $x), "\n"; } catch (Throwable $e) { echo $w, "!", str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
    }
}
echo us([]), us(["x", "y"]), "\n";
"#,
        r#"0:["5",null,"z"]
1:[null,true]
2:{"k":"5"}
3:["a",null,"5"]
4:[null,true]
5:3["b","5"]
6:["first","5"]
7:[null,"5"]
0:["1.5",null,"z"]
1:[null,true]
2:{"k":"1.5"}
3:["a",null,"1.5"]
4:[null,true]
5:3["b","1.5"]
6:["first","1.5"]
7:[null,"1.5"]
0:["1",null,"z"]
1:[null,true]
2:{"k":"1"}
3:["a",null,"1"]
4:[null,true]
5:3["b","1"]
6:["first","1"]
7:[null,"1"]
0:[null,null,"z"]
1:[null,null]
2:{"k":null}
3:["a",null,null]
4:[null,null]
5:3["b",null]
6:["first",null]
7:[null,null]
0:["s",null,"z"]
1:[null,true]
2:{"k":"s"}
3:["a",null,"s"]
4:[null,true]
5:3["b","s"]
6:["first","s"]
7:[null,"s"]
0:0!ns(): Argument #1 must be of type ?string, array given, called in F on line 12
1:1!nb(): Argument #2 must be of type ?bool, array given, called in F on line 13
2:2!ns(): Argument #1 must be of type ?string, array given, called in F on line 14
3:3!ns(): Argument #3 must be of type ?string, array given, called in F on line 8
4:4!nb(): Argument #2 must be of type ?bool, array given, called in F on line 9
5:5!pre(): Argument #3 must be of type ?string, array given, called in F on line 17
6:6!ns(): Argument #2 must be of type ?string, array given, called in F on line 18
7:7!M::s(): Argument #2 must be of type ?string, array given, called in F on line 19
0:["name",null,"z"]
1:1!nb(): Argument #2 must be of type ?bool, Name given, called in F on line 13
2:{"k":"name"}
3:["a",null,"name"]
4:4!nb(): Argument #2 must be of type ?bool, Name given, called in F on line 9
5:3["b","name"]
6:["first","name"]
7:[null,"name"]
0:0!ns(): Argument #1 must be of type ?string, M given, called in F on line 12
1:1!nb(): Argument #2 must be of type ?bool, M given, called in F on line 13
2:2!ns(): Argument #1 must be of type ?string, M given, called in F on line 14
3:3!ns(): Argument #3 must be of type ?string, M given, called in F on line 8
4:4!nb(): Argument #2 must be of type ?bool, M given, called in F on line 9
5:5!pre(): Argument #3 must be of type ?string, M given, called in F on line 17
6:6!ns(): Argument #2 must be of type ?string, M given, called in F on line 18
7:7!M::s(): Argument #2 must be of type ?string, M given, called in F on line 19
0:0!bad
1:1!nb(): Argument #2 must be of type ?bool, Bad given, called in F on line 13
2:2!bad
3:3!bad
4:4!nb(): Argument #2 must be of type ?bool, Bad given, called in F on line 9
5:5!bad
6:6!bad
7:7!bad
[]["x","y"]
"#,
    );
}

/// `?int ...$r` and `?float ...$r` hold elements that `json_encode()` and `foreach` read back.
#[test]
fn test_nullable_numeric_variadics_store_readable_elements() {
    assert_output_and_clean_heap(
        r#"<?php
function ni(?int ...$r) { $o = json_encode($r) . count($r); foreach ($r as $v) { $o .= $v === null ? "N" : $v + 1; } return $o; }
function nf(?float ...$r) { return json_encode($r); }
class A { function ni(?int ...$r) { return json_encode($r); } static function si(int $z, ?int ...$r) { return json_encode($r); } }
function go(mixed $x) { return ni(null, $x, 3) . nf($x, null, 1.5) . (new A)->ni($x) . A::si(1, $x, null); }
echo ni(), ni(4, 3), ni(null), "\n";
foreach ([5, null, "7", 2.0, [1]] as $x) {
    try { echo go($x), "\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"#,
        r#"[]0[4,3]254[null]1N
[null,5,3]3N64[5,null,1.5][5][5,null]
[null,null,3]3NN4[null,null,1.5][null][null,null]
[null,7,3]3N84[7,null,1.5][7][7,null]
[null,2,3]3N34[2,null,1.5][2][2,null]
ni(): Argument #2 must be of type ?int, array given, called in F on line 5
"#,
    );
}

/// Issue repro: a collector first called with ints also collects an unpacked mixed array.
#[test]
fn test_undeclared_variadic_widens_for_an_unpacked_mixed_array() {
    assert_output_and_clean_heap(
        r#"<?php
function h(...$r) { return json_encode($r); }
function k(array $a) { return h(...$a); }
echo h(1, 2), k([1.5, 'x']), "\n";
"#,
        r#"[1,2][1.5,"x"]
"#,
    );
}

/// Calls that collect different types, nothing, or `null` share one readable element layout.
#[test]
fn test_undeclared_variadic_joins_the_types_of_every_call() {
    assert_output_and_clean_heap(
        r#"<?php
function a(...$r) { return json_encode($r); }
echo a(1, 2), a("x", "yy"), "\n";
function b(...$r) { return json_encode($r); }
echo b(), b("x"), b(), "\n";
function c(...$r) { return json_encode($r); }
echo c(1, "x"), c(1.5, null), c("a", [1], true), "\n";
function d(int $n, ...$r) { return $n . json_encode($r); }
function kd(array $a) { return d(1, ...$a); }
echo d(1, 2, 3), kd([1.5, 'x']), d(1, ...[2, "s"]), "\n";
function e(...$r) { return json_encode($r); }
echo e([1]), e(["a" => 1]), e([1.5]), e(null), e(false), e(true), "\n";
function f(...$r) { $o = ""; foreach ($r as $v) { $o .= gettype($v) . ","; } return $o; }
function kf(array $a, mixed $m) { return f(...$a) . f($m) . f(...$m); }
echo f("s"), kf([1.5, 'x'], [true, null]), f(2.5), "\n";
function g(...$r) { return count($r) . $r[0]; }
$floats = [1.5, 2.5];
echo g(1), g(...$floats), "\n";
function s(...$r) { return array_sum($r); }
$ints = [1, 2, 3];
echo s(1, 2), s(...$ints), s(...[4, 5]), s(0.5, 1), "\n";
$fc = c(...);
echo $fc("fc", 2), "\n";
"#,
        r#"[1,2]["x","yy"]
[]["x"][]
[1,"x"][1.5,null]["a",[1],true]
1[2,3]1[1.5,"x"]1[2,"s"]
[[1]][{"a":1}][[1.5]][null][false][true]
string,double,string,array,boolean,NULL,double,
1121.5
3691.5
["fc",2]
"#,
    );
}

/// A collected variable keeps the value it had when it was evaluated, although a later argument
/// or a `__toString()` replaces it before its check, and a refusal still releases it.
#[test]
fn test_variadic_argument_survives_a_later_write_to_its_variable() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("ab", $n) : $n; }
function f(?string ...$r) { return json_encode($r); }
function s(string ...$r) { return json_encode($r); }
$x = mk($argc); echo f($x, $x = "new"), "\n";
$x = mk($argc); echo s($x, $x = "new"), "\n";
$x = mk($argc); echo s(k: $x, j: $x = "new"), "\n";
$x = mk($argc); echo s(...[$x, $x = "mid"], k: $x, j: $x = "new"), "\n";
function loc(int $n) { $y = mk($n); $r = s($y, $y = mk(3)); $z = mk($n + 1); return $r . f($z, $z = mk(2), $z); }
echo loc($argc), "\n";
class W { public function __toString(): string { global $x; $x = str_repeat("zz", 3); return "w"; } }
function any(mixed $v): mixed { return $v; }
$x = mk($argc); echo s(any(new W()), $x), $x, "\n";
function g(int $n) { global $x; $x = mk($n); return s($x, $x = "g", $x); }
echo g($argc), "\n";
function st(int $n) { static $v = null; $v = any(mk($n)); return s($v, $v = any("st"), $v); }
echo st($argc), "\n";
class P { public mixed $p; public function go(int $n) { $this->p = mk($n); return s($this->p, $this->p = "prop", $this->p); } }
echo (new P())->go($argc), "\n";
$x = mk($argc); try { s($x, $x = "new", any([1])); } catch (TypeError $e) { echo explode(",", $e->getMessage())[0], $x, "\n"; }
function m1(mixed $bad, mixed $x) { try { return s($x, $x = "n", $bad); } catch (TypeError $e) { return "refused " . $x; } }
echo m1([1], mk($argc)), m1(3, mk($argc)), "\n";
"#,
        r#"["ab","new"]
["ab","new"]
{"k":"ab","j":"new"}
{"0":"ab","1":"mid","k":"mid","j":"new"}
["ab","ababab"]["abab","abab","abab"]
["w","ab"]zzzzzz
["ab","g","g"]
["ab","st","st"]
["ab","prop","prop"]
s(): Argument #3 must be of type stringnew
refused n["ab","n","3"]
"#,
    );
}

/// The same holds for properties, static properties, array elements and references.
#[test]
fn test_variadic_argument_survives_a_later_write_to_its_place() {
    assert_output_and_clean_heap(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("ab", $n) : $n; }
function any(mixed $v): mixed { return $v; }
function s(string ...$r) { return json_encode($r); }
class P { public mixed $p; public static mixed $q; public function go(int $n) { $this->p = mk($n); return s($this->p, $this->p = "prop", $this->p); }
 public static function sq(int $n) { self::$q = mk($n); return s(self::$q, self::$q = "q", self::$q); } }
echo (new P())->go($argc), P::sq($argc), "\n";
function ar(int $n) { $a = [mk($n), 1]; return s($a[0], $a[0] = "arr", $a[0]); }
echo ar($argc), "\n";
function rf(mixed &$x) { return s($x, $x = "ref", $x); }
function cr(int $n) { $x = mk($n); return rf($x); }
echo cr($argc), "\n";
"#,
        r#"["ab","prop","prop"]["ab","q","q"]
["ab","arr","arr"]
["ab","ref","ref"]
"#,
    );
}

/// An invalid `callable` parameter is refused before any collected argument is converted or
/// checked, also when a runtime array is unpacked into `?string ...$r` or `?bool ...$r`.
#[test]
fn test_callable_parameter_is_refused_before_the_variadic_is_bound() {
    assert_output_and_clean_heap(
        r#"<?php
class S { public function __toString(): string { echo "[ts]"; return "s"; } }
function f(callable $cb, ?string ...$r) { return json_encode($r); }
function g(callable $cb, string ...$r) { return json_encode($r); }
function w(mixed $cb, array $v) { try { return f($cb, ...$v); } catch (TypeError $e) { return explode(", called", $e->getMessage())[0]; } }
function d(mixed $cb, mixed $v) { try { return g($cb, $v); } catch (TypeError $e) { return explode(", called", $e->getMessage())[0]; } }
echo w("nope_fn", [new S()]), "\n";
echo w("nope_fn", [[1]]), "\n";
echo w("strlen", [new S(), 5]), "\n";
echo w("strlen", [[1]]), "\n";
echo d("nope_fn", new S()), "\n";
echo d("strlen", new S()), "\n";
function f3(callable $cb, string $s, ?bool ...$r) { return $s . json_encode($r); }
function w3(mixed $cb, mixed $s, array $v) { try { return f3($cb, $s, ...$v); } catch (TypeError $e) { return explode(", called", $e->getMessage())[0]; } }
echo w3("nope_fn", [1], [5]), "|", w3("strlen", [1], [5]), "|", w3("strlen", 4, [5, null]), "|", w3("nope_fn", new S(), [5]), "\n";
function f4(int $n, callable $cb, ?string ...$r) { return $n . json_encode($r); }
function mix(int $k): array { return $k > 5 ? [] : [$k > 0 ? "nope_fn" : "strlen", new S(), null, 5]; }
function go(int $k) { $v = [$k > 0 ? "nope_fn" : "strlen", new S(), null, 5]; $v[] = 6;
 try { return f4(1, ...$v); } catch (TypeError $e) { return explode(", called", $e->getMessage())[0]; } }
echo go($argc), "|", go($argc - 1), "\n";
"#,
        r#"f(): Argument #1 ($cb) must be of type callable, string given
f(): Argument #1 ($cb) must be of type callable, string given
[ts]["s","5"]
f(): Argument #2 must be of type ?string, array given
g(): Argument #1 ($cb) must be of type callable, string given
[ts]["s"]
f3(): Argument #1 ($cb) must be of type callable, string given|f3(): Argument #2 ($s) must be of type string, array given|4[true,null]|f3(): Argument #1 ($cb) must be of type callable, string given
f4(): Argument #2 ($cb) must be of type callable, string given|[ts]1["s",null,"5","6"]
"#,
    );
}

/// A `null` known at compile time is refused at run time, so the optimizer must keep a
/// discarded call of a pure callee and the `catch` around it, unpacked elements included.
#[test]
fn test_refused_static_null_is_not_optimized_away() {
    assert_output_and_clean_heap(
        r#"<?php
function i(int ...$r) { return 1; }
function b(bool ...$r) { return 1; }
function d(float ...$r) { return 1; }
function n(?int ...$r) { return 1; }
function ns(?string ...$r) { return 1; }
class K { public function __construct(int ...$r) {} public static function s(int ...$r) { return 1; } public function m(bool ...$r) { return 1; } }
function m(TypeError $e) { return explode(", called", $e->getMessage())[0] . "\n"; }
try { i(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { i(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { b(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { d(1.5, null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { n(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { ns("a", null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { $z = null; i($z); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { i(k: null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { i(...[1, null]); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { i(3, ...[null]); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { new K(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { K::s(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
try { (new K())->m(null); echo "ok\n"; } catch (TypeError $e) { echo m($e); }
$c = function (int ...$r) { return 1; };
try { $c(null); echo "ok\n"; } catch (TypeError $e) { echo substr(m($e), -40); }
function inner(array $v) { try { ns(...$v); return "ok\n"; } catch (TypeError $e) { return m($e); } }
echo inner(["a", [1]]), inner(["a", null]);
"#,
        r#"i(): Argument #1 must be of type int, null given
i(): Argument #1 must be of type int, null given
b(): Argument #1 must be of type bool, null given
d(): Argument #2 must be of type float, null given
ok
ok
i(): Argument #1 must be of type int, null given
i(): Argument #1 must be of type int, null given
i(): Argument #2 must be of type int, null given
i(): Argument #2 must be of type int, null given
K::__construct(): Argument #1 must be of type int, null given
K::s(): Argument #1 must be of type int, null given
K::m(): Argument #1 must be of type bool, null given
ment #1 must be of type int, null given
ns(): Argument #2 must be of type ?string, array given
ok
"#,
    );
}

/// Every collected argument is evaluated before the first one is converted: a `__toString()`
/// runs after the later argument, and one that throws does not skip it.
#[test]
fn test_scalar_variadic_converts_after_every_argument_ran() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C { public function __toString(): string { echo "cast "; return "c"; } }
class T { public function __toString(): string { throw new Exception("thrown"); } }
function first(): mixed { return new C(); }
function failing(): mixed { return new T(); }
function later(): mixed { echo "later "; return "s" . "t"; }
function f(string ...$xs) { return json_encode($xs); }
echo f(first(), later()), "\n";
try { echo f(failing(), later()); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "later cast [\"c\",\"st\"]\nlater thrown\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// An array unpacked into a nullable scalar variadic keeps `null`, converts the rest and refuses
/// what PHP refuses, naming the element's argument number, after the regular parameters.
#[test]
fn test_nullable_variadics_convert_unpacked_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function fl(?float ...$r) { foreach ($r as $k => $x) { echo $k, "="; var_dump($x); } }
function in(int $n, ?int ...$r) { return $n . json_encode($r); }
function st(?string ...$r) { return json_encode($r); }
function bo(?bool ...$r) { return json_encode($r); }
function cb(callable $c, ?int ...$r) { return json_encode($r); }
class M { function m(?float ...$r) { return json_encode($r); } }
function fls(array $a) { fl(...$a); }
function ins(array $a) { return in(...$a); }
function sts(array $a) { return st("q" . count($a), ...$a); }
function bos(array $a, array $b) { return bo(...$a, ...$b); }
function cbs(array $a) { return cb(...$a); }
function ms(M $m, array $a) { return $m->m(1, ...$a); }
function attempt(callable $c) {
    try { echo $c(), "\n"; } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
}
fls([1, null, "2.5", true]);
$ints = [$argc, 7];
fl(...$ints);
echo ins([1, null, "3", false]), sts([1, null, 2.5]), bos([0, null], ["x", 1.5]), "\n";
echo sts(["k" => 5]), ms(new M, [null, "4"]), "\n";
attempt(fn() => ins([1, 2, "x"]));
attempt(fn() => ins(["x", "y"]));
attempt(fn() => sts([[1]]));
attempt(fn() => cbs(["no such function", "x"]));
attempt(fn() => ms(new M, [[]]));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"0=float(1)
1=NULL
2=float(2.5)
3=float(1)
0=float(1)
1=float(7)
1[null,3,0]["q3","1",null,"2.5"][false,null,true,true]
{"0":"q1","k":"5"}[1,null,4]
in(): Argument #3 must be of type ?int, string given
in(): Argument #1 ($n) must be of type int, string given
st(): Argument #2 must be of type ?string, array given
cb(): Argument #1 ($c) must be of type callable, string given
M::m(): Argument #2 must be of type ?float, array given
"#
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}
