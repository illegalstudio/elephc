//! Purpose:
//! Array builtins on a variadic parameter that collected names from an array unpacked at run time,
//! and on the declared `array` values that share its storage.
//!
//! Called from:
//! - `cargo test` through `codegen_tests_data`.
//!
//! Key details:
//! - Expected output is PHP's, and each program must end with a clean heap.
//! - The unpacked arrays are built from `$argc`, so no call site knows their keys.

use crate::support::*;

/// Runs `source` and asserts its stdout and a leak-free exit.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Array builtins read and rewrite a variadic that holds names, or a list, like any array.
#[test]
fn test_array_builtins_accept_a_variadic_that_holds_names() {
    assert_clean(
        r#"<?php
function kv(int $n, array $r = ["b" => "B"]): array { if ($n > 0) { $r["q"] = str_repeat("A", $n); } return $r; }
function mk(int $n, ...$v): array { return $n > 0 ? $v : ["none"]; }
function two($b = 0, $q = 0, $z = 0) { return "$b/$q/$z"; }
function o1(mixed ...$r) { return array_map(fn($x) => $x . "!", $r); }
function o2(mixed ...$r) { sort($r); return $r; }
function o3(mixed ...$r) { rsort($r); return $r; }
function o4(mixed ...$r) { usort($r, fn($a, $b) => $a <=> $b); return $r; }
function o5(mixed ...$r) { return array_slice($r, 1); }
function o6(mixed ...$r) { $x = array_shift($r); return [$x, $r]; }
function o7(mixed ...$r) { $x = array_pop($r); return [$x, $r]; }
function o8(mixed ...$r) { return array_reverse($r); }
function o9(mixed ...$r) { return call_user_func_array("two", $r); }
function o10(mixed ...$r) { return array_merge($r, ["z" => 1]); }
function o11(mixed ...$r) { return array_merge($r, ["9"]); }
function o12(mixed ...$r) { return [...$r, "5"]; }
function o15(mixed ...$r) { array_unshift($r, "n"); return $r; }
function o16(mixed ...$r) { return array_filter($r, fn($x) => $x != "1"); }
function o22(mixed ...$r) { asort($r); return $r; }
function o23(mixed ...$r) { arsort($r); return $r; }
function o24(mixed ...$r) { uasort($r, fn($a, $b) => $a <=> $b); return $r; }
function o25(mixed ...$r) { uksort($r, fn($a, $b) => strcmp((string) $a, (string) $b)); return $r; }
function o27(mixed ...$r) { return array_flip($r); }
function o30(mixed ...$r) { return array_diff($r, ["B"]); }
function o31(mixed ...$r) { return array_intersect($r, ["B", "3"]); }
function o33(mixed ...$r) { return array_chunk($r, 2); }
function o34(mixed ...$r) { return array_splice($r, 0, 1); }
function o35(mixed ...$r) { array_splice($r, 0, 1); return $r; }
function o37(mixed ...$r) { return max($r); }
function o38(mixed ...$r) { return array_sum(array_map("strlen", $r)); }
function o39(mixed ...$r) { return array_reduce($r, fn($c, $x) => $c . $x, ""); }
function o40(mixed ...$r) { array_walk($r, function ($v, $k) { echo $k, $v; }); return 1; }
function o53(mixed ...$r) { return count(array_count_values($r)); }
function o55(mixed ...$r) { return array_diff_key($r, ["b" => 1]); }
function o56(mixed ...$r) { return array_intersect_key($r, ["b" => 1, 0 => 1]); }
function o57(mixed ...$r) { return serialize($r) . var_export($r, true); }
function o58(mixed ...$r) { return array_merge(["9"], $r); }
function o61(mixed ...$r) { return end($r) . reset($r) . key($r) . current($r); }
function o66(mixed ...$r) { return vsprintf("%s-%s", $r); }
function show(string $label, mixed $v) { echo $label, ":", json_encode($v), "\n"; }
$n = $argc;
foreach ([kv($n), mk($n, "3", "1", "2")] as $a) {
    show("1", o1(...$a));
    show("2", o2(...$a));
    show("3", o3(...$a));
    show("4", o4(...$a));
    show("5", o5(...$a));
    show("6", o6(...$a));
    show("7", o7(...$a));
    show("8", o8(...$a));
    show("9", o9(...$a));
    show("10", o10(...$a));
    show("11", o11(...$a));
    show("12", o12(...$a));
    show("15", o15(...$a));
    show("16", o16(...$a));
    show("22", o22(...$a));
    show("23", o23(...$a));
    show("24", o24(...$a));
    show("25", o25(...$a));
    show("27", o27(...$a));
    show("30", o30(...$a));
    show("31", o31(...$a));
    show("33", o33(...$a));
    show("34", o34(...$a));
    show("35", o35(...$a));
    show("37", o37(...$a));
    show("38", o38(...$a));
    show("39", o39(...$a));
    show("40", o40(...$a));
    show("53", o53(...$a));
    show("55", o55(...$a));
    show("56", o56(...$a));
    show("57", o57(...$a));
    show("58", o58(...$a));
    show("61", o61(...$a));
    show("66", o66(...$a));
}
"#,
        r#"1:{"b":"B!","q":"A!"}
2:["A","B"]
3:["B","A"]
4:["A","B"]
5:{"q":"A"}
6:["B",{"q":"A"}]
7:["A",{"b":"B"}]
8:{"q":"A","b":"B"}
9:"B\/A\/0"
10:{"b":"B","q":"A","z":1}
11:{"b":"B","q":"A","0":"9"}
12:{"b":"B","q":"A","0":"5"}
15:{"0":"n","b":"B","q":"A"}
16:{"b":"B","q":"A"}
22:{"q":"A","b":"B"}
23:{"b":"B","q":"A"}
24:{"q":"A","b":"B"}
25:{"b":"B","q":"A"}
27:{"B":"b","A":"q"}
30:{"q":"A"}
31:{"b":"B"}
33:[["B","A"]]
34:{"b":"B"}
35:{"q":"A"}
37:"B"
38:2
39:"BA"
bBqA40:1
53:2
55:{"q":"A"}
56:{"b":"B"}
57:"a:2:{s:1:\"b\";s:1:\"B\";s:1:\"q\";s:1:\"A\";}array (\n  'b' => 'B',\n  'q' => 'A',\n)"
58:{"0":"9","b":"B","q":"A"}
61:"ABbB"
66:"B-A"
1:["3!","1!","2!"]
2:["1","2","3"]
3:["3","2","1"]
4:["1","2","3"]
5:["1","2"]
6:["3",["1","2"]]
7:["2",["3","1"]]
8:["2","1","3"]
9:"3\/1\/2"
10:{"0":"3","1":"1","2":"2","z":1}
11:["3","1","2","9"]
12:["3","1","2","5"]
15:["n","3","1","2"]
16:{"0":"3","2":"2"}
22:{"1":"1","2":"2","0":"3"}
23:{"0":"3","2":"2","1":"1"}
24:{"1":"1","2":"2","0":"3"}
25:["3","1","2"]
27:{"3":0,"1":1,"2":2}
30:["3","1","2"]
31:["3"]
33:[["3","1"],["2"]]
34:["3"]
35:["1","2"]
37:"3"
38:3
39:"312"
03112240:1
53:3
55:["3","1","2"]
56:["3"]
57:"a:3:{i:0;s:1:\"3\";i:1;s:1:\"1\";i:2;s:1:\"2\";}array (\n  0 => '3',\n  1 => '1',\n  2 => '2',\n)"
58:["9","3","1","2"]
61:"2303"
66:"3-1"
"#,
    );
}

/// Constructors, overrides, interface implementations, closures and callables collect names the
/// same way.
#[test]
fn test_method_and_closure_variadics_that_hold_names_reach_array_builtins() {
    assert_clean(
        r#"<?php
function kv(int $n): array { $r = ["b" => str_repeat("B", $n)]; if ($n > 0) $r["q"] = "A"; return $r; }
function mk(int $n, ...$v): array { return $n > 0 ? $v : ["zz"]; }
class C {
    public function __construct(public array $all = [], mixed ...$r) { sort($r); $this->all = $r; }
    public function m(mixed ...$r) { return array_map(fn($x) => "<$x>", $r); }
    public static function s(string ...$r) { return array_reverse($r); }
}
class D extends C { public function m(mixed ...$r) { asort($r); return $r; } }
interface I { public function go(...$r); }
class J implements I { public function go(...$r) { uksort($r, fn($a, $b) => strcmp((string)$a, (string)$b)); return $r; } }
function pick(int $n): C { return $n > 0 ? new D() : new C(); }
function run(I $i, array $a) { return $i->go(...$a); }
$n = $argc;
$cl = function (mixed ...$r) { array_shift($r); return $r; };
$fn = fn(int|string ...$r) => array_slice($r, 0, 1);
foreach ([kv($n), mk($n, "3", "1", "2")] as $a) {
    echo json_encode((new C([], ...$a))->all), json_encode((new C)->m(...$a)), json_encode(C::s(...$a)), "\n";
    echo json_encode(pick($n)->m(...$a)), json_encode(run(new J, $a)), "\n";
    echo json_encode($cl(...$a)), json_encode($fn(...$a)), json_encode(call_user_func_array($cl, $a)), "\n";
    $f = C::s(...); echo json_encode($f(...$a)), json_encode(call_user_func_array([new D, "m"], $a)), "\n";
}
"#,
        r#"["A","B"]{"b":"<B>","q":"<A>"}{"q":"A","b":"B"}
{"q":"A","b":"B"}{"b":"B","q":"A"}
{"q":"A"}{"b":"B"}{"q":"A"}
{"q":"A","b":"B"}{"q":"A","b":"B"}
["1","2","3"]["<3>","<1>","<2>"]["2","1","3"]
{"1":"1","2":"2","0":"3"}["3","1","2"]
["1","2"]["3"]["1","2"]
["2","1","3"]{"1":"1","2":"2","0":"3"}
"#,
    );
}

/// `asort()`, `arsort()`, `uasort()`, `uksort()` and `shuffle()` rewrite declared arrays in place,
/// through every receiver, and leave earlier copies alone.
#[test]
fn test_key_preserving_builtins_accept_declared_arrays() {
    assert_clean(
        r#"<?php
function kv(int $n): array { $r = ["b" => str_repeat("B", $n)]; if ($n > 0) $r["q"] = "A"; return $r; }
class P { public array $items = ["x" => 3, "y" => 1]; public static array $st = [5, 4]; }
function byref(array &$a) { asort($a); arsort($a); uasort($a, fn($x, $y) => $x <=> $y); uksort($a, fn($x, $y) => strcmp($x, $y)); }
function sh(array $a) { $keep = $a; shuffle($a); sort($a); return [$keep, $a]; }
function two(array $r) { $c = $r; asort($r); return [$c, $r]; }
$p = new P; asort($p->items); echo json_encode($p->items); arsort($p->items); echo json_encode($p->items);
uasort($p->items, fn($a, $b) => $a <=> $b); echo json_encode($p->items); uksort($p->items, fn($a, $b) => $a <=> $b); echo json_encode($p->items), "\n";
shuffle($p->items); sort($p->items); echo json_encode($p->items), "\n";
asort(P::$st); echo json_encode(P::$st), "\n";
$k = kv($argc); byref($k); echo json_encode($k), json_encode(sh(kv($argc))), json_encode(two(kv($argc))), json_encode(two([3, 1, 2])), "\n";
function names(mixed ...$r) { $copy = $r; uasort($r, function ($a, $b) { return strcmp($a, $b); }); foreach ($r as $k => $v) echo "$k=$v,"; echo json_encode($copy), json_encode(array_diff($r, ["A"])), json_encode(array_intersect_key(["b" => 1, "z" => 2], $r)), "\n"; }
names(...kv($argc)); names("q", "b");
function th(mixed ...$r) { try { uasort($r, function ($a, $b) { throw new Exception("no"); }); } catch (Exception $e) { echo $e->getMessage(), json_encode($r), "\n"; } }
th(...kv($argc));
"#,
        r#"{"y":1,"x":3}{"x":3,"y":1}{"y":1,"x":3}{"x":3,"y":1}
[1,3]
{"1":4,"0":5}
{"b":"B","q":"A"}[{"b":"B","q":"A"},["A","B"]][{"b":"B","q":"A"},{"q":"A","b":"B"}][[3,1,2],{"1":1,"2":2,"0":3}]
q=A,b=B,{"b":"B","q":"A"}{"b":"B"}{"b":1}
1=b,0=q,["q","b"]{"1":"b","0":"q"}[]
no{"b":"B","q":"A"}
"#,
    );
}

/// A closure returns its variadic as an array; by-reference variadics and `func_get_args()`
/// collectors, which never hold names, keep their own storage.
#[test]
fn test_closure_variadics_of_every_kind() {
    assert_clean(
        r#"<?php
function kv(int $n): array { $r = ["b" => "B"]; if ($n > 0) { $r["q"] = str_repeat("A", $n); } return $r; }
$f = fn(...$r) => $r; $g = function (mixed ...$r) { return $r; }; $h = function (&...$r) { $r[0]++; $r[1]++; };
echo json_encode($f(...kv($argc))), json_encode($g(1, ...kv($argc))), json_encode($f(1, 2)), "\n";
$x = 1; $y = 2; $h($x, $y); echo $x, $y, "\n";
$c = function ($a = 5) { return json_encode([func_num_args(), func_get_args()]); }; echo $c(1, 2, 3), $c(), "\n";
$c = function ($a, ...$r) { return json_encode([func_num_args(), func_get_args(), $r]); }; echo $c(1, 2, 3), $c(...["a" => 1, "z" => 2]), "\n";
"#,
        r#"{"b":"B","q":"A"}{"0":1,"b":"B","q":"A"}[1,2]
23
[3,[1,2,3]][0,[]]
[3,[1,2,3],[2,3]][1,[1],{"z":2}]
"#,
    );
}

/// A call from run-time `eval()` source hands names to a compiled variadic.
#[test]
fn test_eval_calls_fill_variadics_with_names() {
    assert_clean(
        r#"<?php
function f(string ...$r) { ksort($r); return array_map("strtolower", $r); }
function g(mixed ...$r) { return array_merge($r, ["t"]); }
class K { function m(mixed ...$r) { return array_reverse($r); } static function s(int ...$r) { return array_sum($r); } }
function kv(int $n): array { $r = ["q" => str_repeat("B", $n)]; if ($n > 0) $r["b"] = "A"; return $r; }
$a = kv($argc); $k = new K;
$code = $argc > 0 ? 'return json_encode([f(...$a), g(1, ...$a), $k->m(...$a), K::s(1, 2, x: 3), g(z: 5), f("X","Y")]);' : '';
echo eval($code), "\n";
"#,
        r#"[{"b":"a","q":"b"},{"0":1,"q":"B","b":"A","1":"t"},{"b":"A","q":"B"},6,{"z":5,"0":"t"},["x","y"]]
"#,
    );
}

/// A stack trace prints the collected names, as PHP does.
#[test]
fn test_stack_trace_prints_collected_names() {
    let out = compile_and_run_capture(
        r#"<?php
function fail(int $n) { if ($n > 0) { throw new Exception("x"); } }
function g(mixed ...$r) { fail(count($r)); }
function kv(int $n): array { $r = ["b" => "B"]; if ($n > 0) { $r["q"] = 3; } return $r; }
g(1, ...kv($argc));
"#,
    );
    assert!(!out.success);
    let trace = format!("{}{}", out.stdout, out.stderr);
    assert!(trace.contains("g(1, b: 'B', q: 3)"), "{trace}");
}
