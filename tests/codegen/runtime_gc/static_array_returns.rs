//! Purpose:
//! Regression tests for functions that return the array of one of their `static` locals.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The static keeps its array for the next call, so every returned array must be independent of
//!   it: before the fix a later call wrote into the caller's array, or used it after it was freed.
//! - A static that starts as `[]` is stored boxed; returning it without a return type aborted.
//! - Every fixture's expected output is PHP's, and every heap must be clean.

use crate::support::*;

/// Runs `body` with heap debugging and checks its output and its heap.
fn assert_clean(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php\n{body}"));
    assert!(out.success, "program failed: {}\nbody: {body}", out.stderr);
    assert_eq!(out.stdout, expected, "body: {body}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}\nbody: {body}",
        out.stderr
    );
}

/// Results kept across calls stay as they were returned, for each element layout.
#[test]
fn test_returned_static_array_is_independent_of_later_calls() {
    assert_clean(
        r#"
function ints(int $q) { static $s = [1]; $s[] = $q; return $s; }
function texts(int $q) { static $s = ["a"]; $s[] = "v" . $q; return $s; }
function keyed(int $q) { static $s = ["k" => 1]; $s["n" . $q] = $q; return $s; }
function mixed1(int $q) { static $s = [1, "a"]; $s[] = $q; return $s; }
function nested(int $q) { static $s = [[1]]; $s[] = [$q]; return $s; }
function typed(int $q): array { static $s = [1]; $s[] = $q; return $s; }
function slot(int $q) { static $s = [1, 2]; $s[0] = $q + 5; return $s; }
$a = ints($argc); $b = ints(2); echo json_encode([$a, $b, ints(3)]), "|";
$a = texts($argc); $b = texts(2); echo json_encode([$a, $b]), "|";
$a = keyed($argc); $b = keyed(2); echo json_encode([$a, $b]), "|";
$a = mixed1($argc); $b = mixed1(2); echo json_encode([$a, $b]), "|";
$a = nested($argc); $b = nested(2); echo json_encode([$a, $b]), "|";
$a = typed($argc); $b = typed(2); echo json_encode([$a, $b]), "|";
$a = slot($argc); $b = slot(2); echo json_encode([$a, $b]);
"#,
        concat!(
            "[[1,1],[1,1,2],[1,1,2,3]]|",
            r#"[["a","v1"],["a","v1","v2"]]|"#,
            r#"[{"k":1,"n1":1},{"k":1,"n1":1,"n2":2}]|"#,
            r#"[[1,"a",1],[1,"a",1,2]]|"#,
            "[[[1],[1]],[[1],[1],[2]]]|",
            "[[1,1],[1,1,2]]|",
            "[[6,2],[7,2]]",
        ),
    );
}

/// The caller may write to, drop or iterate a result without touching the static.
#[test]
fn test_static_array_survives_what_the_caller_does() {
    assert_clean(
        r#"
function add(int $q) { static $s = [1]; $s[] = $q; return $s; }
function table() { static $s = ["a" => 1, "b" => 2]; return $s; }
function nested(array $seen) { add(7); return count($seen); }
$x = add($argc); $x[] = 9; echo json_encode($x), json_encode(add(2)), "|";
add(3); add(4); echo json_encode(add(5)), "|";
foreach (add(6) as $i => $v) { add(0); echo $i; } echo "|";
echo nested(add(8)), count(add(9)), "|";
for ($i = 0; $i < 5; $i++) { $t = table(); $t["c"] = $i; }
echo json_encode([$t, table()]);
"#,
        concat!(
            "[1,1,9][1,1,2]|[1,1,2,3,4,5]|0123456|1517|",
            r#"[{"a":1,"b":2,"c":4},{"a":1,"b":2}]"#,
        ),
    );
}

/// Methods, closures, `iterable` and the paths through `finally` hand out their own array too.
#[test]
fn test_static_array_return_surfaces() {
    assert_clean(
        r#"
class C {
    static function s(int $q) { static $s = [1]; $s[] = $q; return $s; }
    function m(int $q) { static $s = ["k" => "v"]; $s["n" . $q] = "w" . $q; return $s; }
}
$a = C::s($argc); $b = C::s(2); echo json_encode([$a, $b]), "|";
$o = new C; $a = $o->m($argc); $b = $o->m(2); echo json_encode([$a, $b]), "|";
$f = function (int $q) { static $s = [1]; $s[] = $q; return $s; };
$a = $f($argc); $b = $f(2); echo json_encode([$a, $b]), "|";
function it(int $q): iterable { static $s = [1]; $s[] = $q; return $s; }
$a = it($argc); $b = it(2); foreach ($a as $v) { echo $v; } foreach ($b as $v) { echo $v; } echo "|";
function late(int $q) { static $s = [1]; try { $s[] = $q; return $s; } finally { $s[] = 99; } }
$a = late($argc); $b = late(2); echo json_encode([$a, $b]), "|";
function swap(int $q) { static $s = [1]; try { $s[] = $q; return $s; } finally { if ($q > 1) { throw new Exception("e"); } } }
$a = swap($argc); try { swap(2); } catch (Exception $e) { echo $e->getMessage(); } echo json_encode([$a, swap(1)]);
"#,
        concat!(
            "[[1,1],[1,1,2]]|",
            r#"[{"k":"v","n1":"w1"},{"k":"v","n1":"w1","n2":"w2"}]|"#,
            "[[1,1],[1,1,2]]|11112|[[1,1],[1,1,99,2]]|e[[1,1],[1,1,2,1]]",
        ),
    );
}

/// A static that starts empty is returned with its boxed elements, directly or through a copy.
#[test]
fn test_initially_empty_static_array_is_returned() {
    assert_clean(
        r#"
class P { public int $n = 3; }
class R { function all(int $q) { static $s = []; $s[] = $q; return $s; } }
function ints(int $q) { static $s = []; $s[] = $q; return $s; }
function texts(int $q) { static $s = []; $s[] = "v" . $q; return $s; }
function objects() { static $s = []; $s[] = new P; return $s; }
function copied(int $q) { static $s = []; $s[] = $q; $r = $s; return $r; }
function early(int $q) { static $s = []; if ($q > 2) { return $s; } $s[] = $q; return $q > 1 ? $s : []; }
$a = ints($argc); $b = ints(2); $a[] = "x"; echo json_encode([$a, $b, ints(3)]), "|";
echo ints(4)[0] + 1, implode(",", ints(5)), "|";
$a = texts($argc); $b = texts(2); echo json_encode([$a, $b]), "|";
objects(); foreach (objects() as $p) { echo $p->n; } echo objects()[0]->n + 1, "|";
$r = new R; $a = $r->all($argc); $b = $r->all(2); echo json_encode([$a, $b]), "|";
$a = copied($argc); $b = copied(2); echo json_encode([$a, $b]), "|";
echo json_encode([early($argc), early(2), early(3)]);
"#,
        concat!(
            r#"[[1,"x"],[1,2],[1,2,3]]|21,2,3,4,5|[["v1"],["v1","v2"]]|334|"#,
            "[[1],[1,2]]|[[1],[1,2]]|[[],[1,2],[1,2]]",
        ),
    );
}

/// A lazily assigned static keeps its element type, so typed uses of the result still compile.
#[test]
fn test_lazily_assigned_static_array_keeps_its_element_type() {
    assert_clean(
        r#"
class P { public int $n = 3; function get(): int { return $this->n; } }
function pool() { static $s = []; if (!$s) { $s = [new P, new P]; } return $s; }
function second(): P { return pool()[1]; }
echo second()->get(), pool()[0]->get(), count(pool());
"#,
        "332",
    );
}
