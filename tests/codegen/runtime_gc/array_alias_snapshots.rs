//! Purpose:
//! Regression tests for arrays that user code modifies while elephc reads them: an element
//! read whose subscript writes the receiver, a by-value `foreach` over a referenced array, and
//! a user sort whose comparator writes the sorted array by reference.
//!
//! Called from:
//! - The runtime GC codegen integration suite (`codegen_tests_runtime`).
//!
//! Key details:
//! - Each fixture is compared with the output of PHP 8.5 and must end with a clean heap-debug
//!   leak summary: the original bugs read freed cells, wrote into freed storage, or released an
//!   element once too often.
//! - Issues #2776 (element reads), #2839 (by-value foreach) and #2768 (user sorts).

use crate::support::*;

/// Runs `source` under `--heap-debug` and asserts its stdout and a clean leak summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// `$m[f($m)]` reads `$m` after the subscript ran, for a boxed top-level local, a typed local
/// inside a function, a string key built by the callee, and a nested receiver (#2776).
#[test]
fn test_dimension_read_fetches_local_receiver_after_by_ref_subscript() {
    assert_clean(
        r#"<?php
function k(array &$m): int { $m[1] = "SECRET"; return 3; }
$m = ["a", "b", "c", "d"];
echo $m[k($m)], "|";
function k2(array &$m): int { $m[1] = "nine"; return 1; }
function local_read() { $m = ["a", "b"]; return $m[k2($m)]; }
echo local_read(), "|";
function sk(array &$m): string { $m = ["k" . "ey" => str_repeat("v", 3)]; return "k" . "ey"; }
$h = ["old" => "x"];
echo $h[sk($h)], "|";
function nk(array &$z): int { $z[1][0] = 7; return 0; }
$z = [[1, 2], [3, 4]];
echo $z[1][nk($z)], "|";
$n = ["a" => ["a" => "old", "b" => "x"]];
echo $n["a"][($n = ["a" => ["a" => "new"]]) ? "a" : "b"];
"#,
        "d|nine|vvv|7|new",
    );
}

/// Property and static-property receivers are fetched after a subscript that sets them, which
/// is the lazy-loading `$this->cache[$this->load($k)]` pattern (#2776).
#[test]
fn test_dimension_read_fetches_property_receiver_after_subscript() {
    assert_clean(
        r#"<?php
class Cache {
    private array $c = [];
    function load(string $k): string { $this->c[$k] = "v-" . $k; return $k; }
    function get(string $k): string { return $this->c[$this->load($k)]; }
}
echo (new Cache)->get("a"), "|";
class Grid {
    public array $m = [[1, 2]];
    function k(): int { $this->m[0][1] = 9; return 1; }
    function read(): int { return $this->m[0][$this->k()]; }
}
echo (new Grid)->read(), "|";
class Registry {
    public static array $m = [1, 2];
    static function k(): int { self::$m[1] = 5; return 1; }
}
echo Registry::$m[Registry::k()];
"#,
        "v-a|9|5",
    );
}

/// `isset()` and `??` over `$m[f($m)]` probe the array the subscript left, and a subscript that
/// throws after replacing the receiver releases what it staged (#2776).
#[test]
fn test_silent_dimension_reads_fetch_receiver_after_subscript() {
    assert_clean(
        r#"<?php
function add5(array &$m): int { $m[5] = 1; return 5; }
$q = [1];
echo isset($q[add5($q)]) ? "set" : "unset", "|";
$q = [1];
echo $q[add5($q)] ?? "dflt", "|";
class Lazy {
    public array $items = [];
    public int $n = 0;
    function key(): string { $this->items["k" . $this->n] = "item" . $this->n; return "k" . $this->n; }
    function get(): string { $this->n++; return $this->items[$this->key()] ?? "miss"; }
}
$lazy = new Lazy;
for ($i = 0; $i < 3; $i++) { echo $lazy->get(), ","; }
function thr(array &$m): int { $m = [str_repeat("x", 2)]; throw new Exception("e"); }
$t = [1];
try { echo $t[thr($t)]; } catch (Exception $e) { echo "caught ", count($t), " ", $t[0]; }
"#,
        "set|1|item1,item2,item3,caught 1 xx",
    );
}

/// A by-value `foreach` over a referenced array iterates the array as it was when the loop
/// started, whichever name the body shifts, pops or replaces it through (#2839).
#[test]
fn test_by_value_foreach_over_reference_iterates_snapshot() {
    assert_clean(
        r#"<?php
$a = [1, 2, 3, 4];
$r = &$a;
foreach ($r as $v) { echo $v; array_shift($r); }
echo ":", count($a), "|";
$a = [1, 2, 3, 4];
$r = &$a;
foreach ($a as $v) { echo $v; array_splice($r, 0, 1); }
echo ":", count($a), "|";
function shift_param(array &$s) {
    foreach ($s as $v) { echo $v; array_shift($s); }
    echo ":", count($s), "|";
}
$a = [1, 2, 3, 4];
shift_param($a);
function pop_param(array &$s) {
    foreach ($s as $v) { echo $v; array_pop($s); }
    echo ":", count($s), "|";
}
$a = [1, 2, 3, 4];
pop_param($a);
$h = ["x" => "a", "y" => "b"];
$hr = &$h;
foreach ($hr as $k => $v) { echo $k, $v; $h = []; }
echo ":", count($h), "|";
$g = [1, 2, 3];
function via_global() {
    global $g;
    foreach ($g as $v) { echo $v; array_shift($g); }
    echo ":", count($g);
}
via_global();
"#,
        "1234:0|1234:0|1234:0|1234:0|xayb:0|123:0",
    );
}

/// A by-value loop over a reference that leaves through `return`, `break` or a throw releases
/// the reference the loop took on its snapshot (#2839).
#[test]
fn test_by_value_foreach_over_reference_releases_snapshot_on_every_exit() {
    assert_clean(
        r#"<?php
function early(array &$s) {
    foreach ($s as $k => $v) { if ($v == 3) return $k; array_shift($s); }
    return -1;
}
$a = [1, 2, 3, 4];
echo early($a), ":", count($a), "|";
function stop(array &$s) {
    foreach ($s as $v) { echo $v; $s = ["x"]; if ($v == 2) break; }
    echo ":", count($s), "|";
}
$a = [1, 2, 3];
stop($a);
function fail(array &$s) {
    foreach ($s as $v) { array_shift($s); if ($v == 2) throw new Exception("t" . $v); }
}
$a = [1, 2, 3];
try { fail($a); } catch (Exception $e) { echo $e->getMessage(), ":", count($a); }
"#,
        "2:2|12:1|t2:1",
    );
}

/// A comparator that appends to, replaces or unsets entries of the array it sorts by reference
/// cannot change the sort, and the sorted copy replaces whatever it left (#2768).
#[test]
fn test_user_sorts_sort_a_copy_when_comparator_writes_array_by_reference() {
    assert_clean(
        r#"<?php
$a = [3, 1, 2];
usort($a, function ($x, $y) use (&$a) { $a[] = 0; return $x <=> $y; });
echo implode(",", $a), "|";
$d = ["s3", "s1", "s2", "s5", "s4"];
usort($d, function ($x, $y) use (&$d) {
    $d[0] = "q" . strlen($x);
    for ($i = 0; $i < 20; $i++) { $d[] = "pad" . $i; }
    return strcmp($x, $y);
});
echo implode(",", $d), "|";
$c = [5 => 1, 3 => 2, 9 => 3];
uksort($c, function ($x, $y) use (&$c) { $c = []; return $x <=> $y; });
echo json_encode($c), "|";
$b = ["c" => 3, "a" => 1, "b" => 2];
uasort($b, function ($x, $y) use (&$b) { $b["n" . count($b)] = 7; unset($b["a"]); return $x <=> $y; });
echo json_encode($b), "|";
$g = [5, 3, 9, 1];
function cmpg($x, $y) { global $g; $g[] = 100; $g = array_slice($g, 1); return $x <=> $y; }
function sortg() { global $g; usort($g, 'cmpg'); echo implode(",", $g); }
sortg();
"#,
        "1,2,3|s1,s2,s3,s4,s5|{\"3\":2,\"5\":1,\"9\":3}|{\"a\":1,\"b\":2,\"c\":3}|1,3,5,9",
    );
}

/// `isset()`, `empty()` and `??` on a typed local, property or static property inside a
/// function evaluate a subscript that grows the receiver by reference before they probe it,
/// including when the growth reallocates the hash (#2776).
#[test]
fn test_isset_empty_and_coalesce_fetch_typed_receiver_after_subscript() {
    assert_clean(
        r#"<?php
function addk(array &$m): string { $m["k"] = 1; return "k"; }
function addmany(array &$m): string { for ($i = 0; $i < 200; $i++) { $m["key$i"] = $i; } return "key150"; }
function addn(array &$m): int { $m[1][2] = 5; return 2; }
function probes(): array {
    $a = ["a" => 1]; $b = ["a" => 1]; $c = ["a" => 1]; $d = ["a" => 1]; $n = [[1], [1]];
    return [
        isset($a[addk($a)]), isset($b[addmany($b)]), empty($c[addmany($c)]),
        $d[addmany($d)] ?? "none", isset($n[1][addn($n)]), empty($n[1][addn($n)]),
    ];
}
echo json_encode(probes()), "|";
class Cache {
    private array $c = ["z" => 0];
    public static array $s = ["z" => 0];
    function load(string $k): string { for ($i = 0; $i < 40; $i++) { $this->c["p$i"] = $i; } $this->c[$k] = "v"; return $k; }
    static function sload(string $k): string { for ($i = 0; $i < 40; $i++) { self::$s["p$i"] = $i; } self::$s[$k] = "v"; return $k; }
    function probes(): array {
        return [isset($this->c[$this->load("a")]), empty($this->c[$this->load("b")]), $this->c[$this->load("c")] ?? "none"];
    }
    static function sprobes(): array { return [isset(self::$s[self::sload("a")]), empty(self::$s[self::sload("b")])]; }
}
echo json_encode((new Cache())->probes()), json_encode(Cache::sprobes());
"#,
        "[true,true,false,150,true,false]|[true,false,\"v\"][true,false]",
    );
}

/// The packed-list form of the probes above: a subscript that appends to the list it indexes
/// is evaluated before the list is fetched (#2776).
#[test]
fn test_isset_empty_and_coalesce_fetch_list_after_growing_subscript() {
    let out = compile_and_run(
        r#"<?php
function addl(array &$m): int { for ($i = 0; $i < 200; $i++) { $m[] = $i + 1; } return 150; }
function probes(): array {
    $a = [1]; $b = [1]; $c = [1];
    return [isset($a[addl($a)]), empty($b[addl($b)]), $c[addl($c)] ?? "none"];
}
echo json_encode(probes());
"#,
    );
    assert_eq!(out, "[true,false,150]");
}

/// A key-preserving user sort of a packed list that another name shares keeps its keys and
/// releases the list exactly once. A comparator that captures the list keeps its layout, so
/// the sorted copy is renumbered (documented in docs/php/types.md) without touching the
/// storage the comparator replaced.
#[test]
fn test_key_preserving_user_sorts_of_shared_lists_release_once() {
    assert_clean(
        r#"<?php
function shared() { $a = [4, 2, 8, 6]; $r = &$a; uasort($a, function ($x, $y) { return $x <=> $y; }); echo json_encode($a), json_encode($r), "|"; }
shared();
function captured() {
    $a = [4, 2, 8, 6];
    uasort($a, function ($x, $y) use (&$a) { unset($a[0]); $a[] = 1; return $x <=> $y; });
    $b = [40, 20, 80, 60];
    uksort($b, function ($x, $y) use (&$b) { $b = [1]; return $y <=> $x; });
    echo json_encode($a), json_encode($b);
}
captured();
"#,
        "{\"1\":2,\"0\":4,\"3\":6,\"2\":8}{\"1\":2,\"0\":4,\"3\":6,\"2\":8}|[2,4,6,8][80,60,40,20]",
    );
}

/// PHP fetches a property chain (`$o->a->b[...]`) and a nested dimension of a static property
/// only after the subscripts, while a call receiver is evaluated before them (#2776).
#[test]
fn test_dimension_read_fetches_property_chain_after_subscript_but_call_before() {
    assert_clean(
        r#"<?php
class ChainIn { public $b = ["k" => "OLD"]; }
class ChainOut { public $a; function __construct() { $this->a = new ChainIn(); } }
function chainReplaceObject(ChainOut $o): string { $o->a = new ChainIn(); $o->a->b = ["k" => "NEW"]; return "k"; }
function chainReplaceProperty(ChainOut $o): string { $o->a->b = ["k" => "NEW"]; return "k"; }
class ChainStatic { public static $s = [0 => ["k" => "OLD"]]; }
function chainStatic(): string { ChainStatic::$s = [0 => ["k" => "NEW"]]; return "k"; }
function chainSource(): array { global $chainGlobal; return $chainGlobal; }
function chainGlobalWrite(): string { global $chainGlobal; $chainGlobal = ["k" => "NEW"]; return "k"; }
$chainGlobal = ["k" => "OLD"];
function chains(): void {
    $o = new ChainOut();
    echo $o->a->b[chainReplaceObject($o)], "|";
    $o = new ChainOut();
    echo $o->a->b[chainReplaceProperty($o)], "|", isset($o->a->b[chainReplaceProperty($o)]) ? "set" : "unset", "|";
    echo ChainStatic::$s[0][chainStatic()], "|", chainSource()[chainGlobalWrite()];
}
chains();
"#,
        "NEW|NEW|set|NEW|OLD",
    );
}

/// `??` on an `ArrayAccess` receiver evaluates the subscript first too: a subscript that
/// replaces the object is probed on the new one, and its key string is released (#2776).
#[test]
fn test_coalesce_fetches_array_access_receiver_after_subscript() {
    assert_clean(
        r#"<?php
class Box implements ArrayAccess {
    public function __construct(public array $d) {}
    function offsetExists(mixed $o): bool { echo "E($o)"; return isset($this->d[$o]); }
    function offsetGet(mixed $o): mixed { echo "G($o)"; return $this->d[$o]; }
    function offsetSet(mixed $o, mixed $v): void { $this->d[$o] = $v; }
    function offsetUnset(mixed $o): void { unset($this->d[$o]); }
}
class Holder {
    public ?Box $b = null;
    public mixed $m = null;
    public array $a = [];
    function key(string $k): string {
        $this->b = new Box([$k . "1" => "new"]);
        $this->m = new Box([$k . "1" => ["x" => "deep"]]);
        $this->a = [$k . "1" => new Box(["x" => 7])];
        return $k . "1";
    }
    function probe(): void {
        echo $this->b[$this->key("p")] ?? "none", "|", $this->m[$this->key("q")]["x"] ?? "none", "|";
        echo $this->a[$this->key("r")]["x"] ?? "none", "|", $this->a[$this->key("s")]["zz"] ?? "none", "|";
    }
}
(new Holder)->probe();
function swap(&$o) { $o = new Box(["y1" => "swapped"]); return "y" . "1"; }
$o = new Box([]);
echo $o[swap($o)] ?? "none", "|";
function make(): Box { echo "make "; return new Box(["y1" => "call"]); }
function key_of(): string { echo "key "; return "y1"; }
echo make()[key_of()] ?? "none";
"#,
        "E(p1)G(p1)new|E(q1)G(q1)deep|E(x)G(x)7|E(zz)none|E(y1)G(y1)swapped|make key E(y1)G(y1)call",
    );
}
