//! Purpose:
//! Heap-debug regressions for function static locals: array values, initializers with
//! observable side effects, concrete values stored into a boxed static, and reads of what
//! an earlier call stored.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The initializer is evaluated only while the static is unset, as in PHP: a constructor
//!   in it runs once, not on every call. A recursive call made by the initializer can set
//!   the static first; PHP keeps that innermost value, so the outer one must be released.
//! - An append can relocate the array through `__rt_array_grow`, so the static symbol must
//!   receive the new pointer; otherwise it keeps the freed block and later calls read garbage.
//! - Code after an `if` can be copied into both arms, so one arm stores a concrete string into
//!   a static the other arm made Mixed. The string's owned copy must move into the box.

use crate::support::{compile_and_run_with_heap_debug, without_ir_opt};

/// Static array initializers do not leak per call, and appends survive growth.
#[test]
fn test_static_array_locals_keep_growth_and_release_later_initializers() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function remember(string $key, string $value): string {
    static $seen = ["seed" => "s"];
    $seen[$key] = $value;
    return implode(",", array_keys($seen));
}
function history(string $entry): int {
    static $log = ["start"];
    $log[] = $entry;
    return count($log);
}
function rows(): int {
    static $rows = [[0]];
    $rows[] = [count($rows)];
    return count($rows);
}
function run(): void {
    for ($i = 0; $i < 40; $i++) { remember("k" . ($i % 3), "v" . $i); history("e" . $i); rows(); }
    echo remember("z", "last"), "|", history("end"), "|", rows(), "\n";
}
run();
"#,
    );
    assert_eq!(out.stdout, "seed,k0,k1,k2,z|42|42\n", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "static array locals leaked: {}",
        out.stderr
    );
}

/// An object initializer runs its constructor once, and the static's destructor runs at exit.
///
/// PR #968 review: evaluating the initializer on every call printed `F,D,F,DONE,D` — a second
/// object built and destroyed on the second call — where PHP prints `F,F,DONE,D`. Recursion
/// through the initializer and a throwing initializer pin the rest of the PHP contract: the
/// innermost initialization wins, and a throw leaves the static unset for the next call.
#[test]
fn test_static_initializer_is_evaluated_only_until_the_static_is_set() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C {
    public function __construct(public string $n) {}
    public function __destruct() { echo "D\n"; }
}
function f(): string {
    static $c = new C("a");
    echo "F\n";
    return $c->n;
}
function side(string $s): string { echo "side {$s}\n"; return $s; }
function nested(int $d): string {
    static $x = $d < 2 ? nested($d + 1) . "<{$d}" : side("base");
    return $x;
}
function boom(bool $fail): string { if ($fail) { throw new Exception("boom"); } return side("ok"); }
function retried(bool $fail): string {
    static $y = boom($fail);
    return $y;
}
f();
f();
echo nested(0), "|", nested(5), "\n";
try { retried(true); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
echo retried(false), "|", retried(true), "\n";
echo "DONE\n";
"#,
    );
    assert_eq!(
        out.stdout,
        "F\nF\nside base\nbase|base\nboom\nside ok\nok|ok\nDONE\nD\n",
        "stderr: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "static initializers leaked: {}",
        out.stderr
    );
}

/// A static filled on the first call is read back on later calls (#2761).
///
/// `static $memo = [];` typed the static as an empty array for the whole body, so a call that
/// skipped the filling branch read an element of `array<never>`: an "Undefined array key"
/// warning and a garbage value. With a declared `string` key, string keys or array values the
/// program did not compile at all.
#[test]
fn test_static_empty_array_cache_reads_entries_stored_by_earlier_calls() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function cached($k) {
    static $memo = [];
    if (!isset($memo[$k])) {
        $memo[$k] = strlen($k);
    }
    return $memo[$k];
}
function scaled(int $k) {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = $k * 10; }
    return $memo[$k];
}
function typed(string $k): int {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = strlen($k); }
    return $memo[$k];
}
function pairs(string $k): array {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = [1.5, 2.5]; }
    return $memo[$k];
}
function keyed(): int {
    static $m = [];
    if (count($m) == 0) { $m["a"] = 7; return 0; }
    return $m["a"];
}
function pushed(): string {
    static $m = [];
    if (count($m) == 0) { $m[] = "x"; return "-"; }
    return $m[0] . count($m);
}
var_dump(cached("abc"), cached("abc"), cached("de"));
var_dump(scaled(3), scaled(3));
var_dump(typed("abc"), typed("abc"));
echo implode(",", pairs("p")), "|", implode(",", pairs("p")), "\n";
var_dump(keyed(), keyed());
var_dump(pushed(), pushed());
"#,
    );
    assert_eq!(
        out.stdout,
        "int(3)\nint(3)\nint(2)\nint(30)\nint(30)\nint(3)\nint(3)\n1.5,2.5|1.5,2.5\nint(0)\nint(7)\nstring(1) \"-\"\nstring(2) \"x1\"\n",
        "stderr: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "static array caches leaked: {}",
        out.stderr
    );
}

/// Branch arms store concrete strings into a static whose slot another arm widened to Mixed.
///
/// The string arm failed to compile ("store_static_local assigning PHP type Str to static
/// local $s with PHP type Mixed"). Literal, computed and call-result strings, arrays and
/// objects go through both arms repeatedly, with the EIR optimizer on and off, so every store
/// retires an occupant left by either arm.
#[test]
fn test_static_mixed_slot_boxes_concrete_values_stored_by_branch_arms() {
    let source = r#"<?php
function make(string $x): string { return $x . "!"; }
function literal($q, mixed $z) { static $s; $n = $z; if ($q) { $n = "local"; } $s = $n; return $s; }
function owned(int $q, mixed $z) { static $s; $n = $z; if ($q) { $n = "own" . $q; } $s = $n; return $s; }
function called(int $q, mixed $z) { static $s = null; $n = $z; if ($q) { $n = make("p" . $q); } $s = $n; return $s; }
function read(int $q, mixed $z) { static $s; $n = $z; if ($q) { $n = "r" . $q; } $s = $n; $s = $s; $t = $s; return "[{$s}]" . $t; }
function cleared(int $q, mixed $z) { static $s = []; $n = $z; if ($q) { $n = "t" . $q; } $s = $n; $r = "<" . $s . ">"; $s = null; return $r; }
function items(int $q, mixed $z) { static $s; $n = $z; if ($q) { $n = [$q, "e" . $q]; } $s = $n; return $s; }
function boxed(int $q, mixed $z) { static $s; $n = $z; if ($q) { $n = new ArrayObject([$q]); } $s = $n; return $s; }
echo literal(1, "a"), "|", literal(0, "b"), "|", literal(0, 7), "|", literal(1, 7), "\n";
$total = 0;
for ($i = 0; $i < 60; $i++) {
    $q = $i % 3;
    $total += strlen((string) literal($q, "a" . $i)) + strlen((string) literal($q, $i));
    $total += strlen((string) owned($q, "zz" . $i)) + strlen((string) called($q, "b" . $i)) + strlen(read($q, "c" . $i)) + strlen(cleared($q, $i));
    $r = items($q, "s" . $i);
    $total += is_array($r) ? count($r) : strlen($r);
    $r = boxed($q, "s" . $i);
    $total += is_string($r) ? strlen($r) : count($r);
}
echo $total, "\n";
"#;
    let expected = "local|b|7|local\n1764\n";
    let check = |mode: &str| {
        let out = compile_and_run_with_heap_debug(source);
        assert_eq!(out.stdout, expected, "ir-opt {mode}, stderr: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "ir-opt {mode}: static branch stores leaked: {}",
            out.stderr
        );
    };
    check("default");
    without_ir_opt(|| check("off"));
}

/// Compiles `source` with the EIR optimizer on and off and expects `expected` with a clean heap.
pub(super) fn assert_static_program(source: &str, expected: &str) {
    let check = |mode: &str| {
        let out = compile_and_run_with_heap_debug(source);
        assert_eq!(out.stdout, expected, "ir-opt {mode}, stderr: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "ir-opt {mode}: static locals leaked: {}",
            out.stderr
        );
    };
    check("default");
    without_ir_opt(|| check("off"));
}

/// A static read before it is reassigned yields what an earlier call stored, whatever its type.
///
/// Such reads used the initializer's type, so they printed `0`, `NULL` or a raw pointer, or the
/// program was refused. Covers scalar, null, string, array and object initializers, stores from
/// assignments, `foreach`, `list()` and assignment expressions, methods and closures.
#[test]
fn test_static_reads_before_reassignment_see_the_stored_type() {
    assert_static_program(
        r#"<?php
class Item { public int $v = 1; }
function fromInt(mixed $z) { static $s = 0; $o = $s; $s = $z; return $o; }
function fromNull(mixed $z) { static $s; $o = $s; $s = $z; return $o; }
function fromText(mixed $z) { static $s = "seed"; $o = $s; $s = $z; return $o; }
function fromArray(mixed $z) { static $s = [1, 2]; $o = $s; $s = $z; return $o; }
function toFloat(int $n) { static $s = 0; $o = $s; $s = $n + 0.5; return $o; }
function toNull(bool $b) { static $s = 5; $o = $s; $s = $b ? null : 6; return $o; }
function toObject(bool $b): string { static $s = null; $o = $s === null ? "none" : "v" . $s->v; if ($b) { $s = new Item(); $s->v = 7; } else { $s = null; } return $o; }
function byLoop(array $a) { static $s = 0; $o = $s; foreach ($a as $s) { } return $o; }
function byList(array $a) { static $s = 0; $o = $s; [$s, $t] = $a; return $o; }
function byExpr(string $z) { static $s = 0; $o = $s; if (($s = $z) !== "") { } return $o; }
class Holder { function step(mixed $z) { static $s = 1; $o = $s; $s = $z; return $o; } }
$closure = function (mixed $z) { static $s = 1; $o = $s; $s = $z; return $o; };
$holder = new Holder();
foreach (["a", 2.5, null, 7] as $z) {
    echo json_encode([fromInt($z), fromNull($z), fromText($z), fromArray($z), $holder->step($z), $closure($z)]), "\n";
}
var_dump(toFloat(1), toFloat(2), toNull(true), toNull(false), toNull(false));
echo toObject(true), toObject(false), toObject(true), "\n";
var_dump(byLoop(["x", "y"]), byLoop(["z"]), byList(["p", "q"]), byList(["r", "s"]), byExpr("m"), byExpr("n"));
"#,
        "[0,null,\"seed\",[1,2],1,1]\n[\"a\",\"a\",\"a\",\"a\",\"a\",\"a\"]\n[2.5,2.5,2.5,2.5,2.5,2.5]\n[null,null,null,null,null,null]\n\
         int(0)\nfloat(1.5)\nint(5)\nNULL\nint(6)\nnonev7none\n\
         int(0)\nstring(1) \"y\"\nint(0)\nstring(1) \"p\"\nint(0)\nstring(1) \"m\"\n",
    );
}

/// The memo idiom keeps its non-null type after every guard that proves the static was filled.
#[test]
fn test_static_memo_guards_keep_the_stored_type() {
    assert_static_program(
        r#"<?php
class Item { public int $v = 1; function n(): string { return "I" . $this->v; } }
function strict(): Item { static $s = null; if ($s === null) { $s = new Item(); } $s->v++; return $s; }
function falsy(): Item { static $s; if (!$s) { $s = new Item(); } $s->v++; return $s; }
function vacant(): array { static $s = null; if (empty($s)) { $s = [1, 2]; } return $s; }
function loose(): string { static $s = null; if ($s == null) { $s = "x"; } else { $s .= "y"; } return $s; }
function early(int $n): array { static $s = null; if ($s !== null) { return $s; } $s = [$n]; return $s; }
function coalesced(): int { static $n = null; $n ??= 5; $n++; return $n; }
echo strict()->n(), strict()->n(), falsy()->n(), falsy()->n(), "\n";
echo count(vacant()), count(vacant()), loose(), loose(), loose(), early(4)[0], early(9)[0], "\n";
echo coalesced(), coalesced(), "\n";
"#,
        "I2I3I2I3\n22xxyxyy44\n67\n",
    );
}

/// `static $s = $param;` keeps its own copy: the caller's value is freed or reused afterwards.
#[test]
fn test_static_initialized_from_a_borrowed_value_owns_it() {
    assert_static_program(
        r##"<?php
class Item { public int $v = 1; function __destruct() { echo "d"; } }
function text(string $x): string { static $s = $x; return $s; }
function items(array $x): string { static $s = $x; return implode(",", $s); }
function boxed(mixed $x) { static $s = $x; return $s; }
function item(Item $x): int { static $s = $x; return $s->v; }
for ($i = 1; $i < 4; $i++) {
    $o = new Item();
    $o->v = $i;
    echo text("val" . $i), items([$i, $i + 1]), boxed("b" . $i), item($o), "\n";
    $noise = str_repeat("#", 3 + $i);
}
"##,
        "val11,2b11\nval11,2b11\ndval11,2b11\ndd",
    );
}
