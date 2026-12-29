//! Purpose:
//! Heap-debug regressions for references to function static locals: writes through every kind
//! of reference, bindings that end with the call, and statics returned by reference.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - A static the body takes by reference lives in a managed reference cell its symbol owns.
//!   Each call binds the name to that cell, so a missed release or retain shows up as a leak
//!   or a use after free once the function has run a few times.
//! - Expected output is what PHP prints.

use super::static_local_initializers::assert_static_program;

/// A write through any reference to a static is visible to the next call.
///
/// Those writes went to the frame's copy of the value: the next call read the old one, printed
/// garbage or crashed, or the program was refused. Covers `=&`, by-reference arguments,
/// captures, `foreach`, array elements, methods, closures and writes that change the type.
#[test]
fn test_writes_through_static_references_survive_the_call() {
    assert_static_program(
        r#"<?php
class Item { public int $v = 1; }
class Tally { function add(int $n): int { static $t = 0; $r = &$t; $r += $n; return $t; } }
function bump(int &$n): void { $n += 5; }
function put(&$slot, $value) { $slot = $value; }
function push(array &$list, mixed $value): void { $list["k" . count($list)] = $value; }
function make(?Item &$item): void { if ($item === null) { $item = new Item(); } $item->v++; }
function alias(mixed $v) { static $s = 0; $o = $s; $r = &$s; $r = $v; return $o; }
function text(string $v): string { static $s = "a"; $r = &$s; $r .= $v; $s .= "-"; return $r; }
function rows(mixed $v): int { static $a = [1, 2]; $r = &$a; $r[] = $v; $a["k"] = $v; return count($r); }
function argInt(): int { static $n = 0; bump($n); return $n; }
function argAny(mixed $v) { static $n = 0; $o = $n; put($n, $v); return $o; }
function argList(mixed $v) { static $a = []; $o = $a["k0"] ?? "none"; push($a, $v); return $o; }
function argItem(): int { static $item = null; make($item); return $item->v; }
function capture(int $n) { static $s = 0; $add = function () use (&$s, $n) { $s += $n; }; $add(); $add(); return $s; }
function each(int $n): string { static $a = [1, 2]; foreach ($a as &$x) { $x += $n; } unset($x); return implode(",", $a); }
function element(string $v): string { static $a = ["x" => "s"]; $r = &$a["x"]; $r .= $v; return $a["x"]; }
function shared(string $v): string { static $s = "e"; $box = [&$s]; $box[0] .= $v; return $s; }
function sorted(int $v): string { static $a = [5, 3]; $a[] = $v; sort($a); return implode(",", $a); }
$tally = new Tally();
$closure = function (int $n) { static $s = 0; $r = &$s; $r += $n; return $s; };
foreach (["x", 2.5, null, [1], 7] as $v) {
    echo json_encode([alias($v), argAny($v), argList($v), rows($v)]), "\n";
}
for ($i = 1; $i < 4; $i++) {
    echo json_encode([text("t$i"), argInt(), argItem(), capture($i), each($i), element("e$i"), shared("s$i"),
        sorted($i), $tally->add($i), $closure($i)]), "\n";
}
"#,
        r#"[0,0,"none",4]
["x","x","x",5]
[2.5,2.5,"x",6]
[null,null,"x",7]
[[1],[1],"x",8]
["at1-",5,2,2,"2,3","se1","es1","1,3,5",1,1]
["at1-t2-",10,3,6,"4,5","se1e2","es1s2","1,2,3,5",3,3]
["at1-t2-t3-",15,4,12,"7,8","se1e2e3","es1s2s3","1,2,3,3,5",6,6]
"#,
    );
}

/// Rebinding, unsetting, recursion, loops and early exits only touch the name's binding.
///
/// `$s = &$x` and `unset($s)` leave the static in its cell. A `static` inside a loop runs again
/// while the name is still bound, and must release that binding instead of leaking the cell.
#[test]
fn test_static_reference_bindings_end_with_the_call() {
    assert_static_program(
        r#"<?php
class Loud { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, " "; } }
function rebind(): int { static $s = 0; $s++; $o = $s; $x = 9; $s = &$x; $s = 50; return $o; }
function drop(int $v) { static $s = 1; $o = $s; $r = &$s; $r = $v; unset($s); $s = "loc"; return $o . $s; }
function depth(int $n) { static $d = 0; $r = &$d; $r++; $m = $n > 0 ? depth($n - 1) : $d; $r--; return $m; }
function seed(int $n): int { return $n > 0 ? nested($n - 1) + 1 : 5; }
function nested(int $n): int { static $s = seed($n); $r = &$s; $r++; return $s; }
function looped(): int { for ($i = 0; $i < 3; $i++) { static $s = 0; $r = &$s; $r++; } return $s; }
function maybe(int $i) { if ($i % 2) { static $s = "m"; $r = &$s; $r .= $i; return $s; } return "-"; }
function fail(string $v): string { static $s = "f"; $r = &$s; $r .= $v; if ($v === "!") { throw new Exception($s); } return $s; }
function counter() { static $n = 0; return function () use (&$n) { return ++$n; }; }
function gen(int $v) { static $s = 0; $r = &$s; $r += $v; yield $s; $r += $v; yield $s; }
function loud(string $n): string { static $s = null; $r = &$s; $r = new Loud($n); return $s->n; }
echo rebind(), rebind(), " ", drop(4), drop(5), drop(6), " ", depth(4), depth(2), " ", nested(2), " ", nested(0), "\n";
echo looped(), looped(), " ", maybe(1), maybe(2), maybe(3), " ", fail("a");
try { fail("!"); } catch (Exception $e) { echo " ", $e->getMessage(); }
$a = counter(); $b = counter();
echo " ", fail("b"), " ", $a(), $b(), $a(), "\n";
foreach ([1, 2] as $v) { foreach (gen($v) as $x) { echo $x, " "; } }
echo loud("a"), " ", loud("b"), " end ";
"#,
        r#"12 1loc4loc5loc 53 8 9
36 m1-m13 fa fa! fa!b 123
1 2 4 6 a ~a b end ~b "#,
    );
}

/// A function that returns a static by reference hands out the static itself.
///
/// The return was refused. The cell holds the declared result type, or anything without one.
#[test]
fn test_static_returned_by_reference_shares_its_storage() {
    assert_static_program(
        r#"<?php
class Item { public int $v = 1; }
class Registry { public static function &all(): array { static $all = []; return $all; } }
function &level(): int { static $n = 1; return $n; }
function &any() { static $s = 1; return $s; }
function &item(): ?Item { static $s = null; if ($s === null) { $s = new Item(); } return $s; }
$n = &level(); $n = 5; $m = &level(); $m++;
$all = &Registry::all(); $all["x"] = 5; $again = &Registry::all(); $again["y"] = "z";
$it = &item(); $it->v = 9;
echo level(), $n, " ", json_encode(Registry::all()), " ", item()->v, "\n";
$s = &any();
foreach (["str", [1, 2], null, 2.5] as $v) { $s = $v; echo json_encode(any()), "\n"; }
"#,
        r#"66 {"x":5,"y":"z"} 9
"str"
[1,2]
null
2.5
"#,
    );
}
