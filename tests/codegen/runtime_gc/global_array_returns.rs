//! Purpose:
//! Regression tests for functions without a return type that return a `global` array.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Globals are stored boxed, so a write to one of their elements stores a boxed element. Before
//!   the fix, returning such an array aborted on the typed element contract inferred for it.
//! - The write can sit in any body of the program, not only in the one that returns the global.
//! - A packed array returned where a keyed result was inferred was read as a hash and crashed.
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

/// Arrays a function appended to and returned stay independent of later calls.
#[test]
fn test_returned_appended_global_array() {
    assert_clean(
        r#"
$i = [1]; $e = []; $s = ["a"]; $n = [[1]]; $v = null;
function ints(int $q) { global $i; $i[] = $q; return $i; }
function none(int $q) { global $e; $e[] = $q; return $e; }
function texts(int $q) { global $s; $s[] = "v" . $q; return $s; }
function nested(int $q) { global $n; $n[] = [$q]; return $n; }
function nulls(int $q) { global $v; $v[] = $q; return $v; }
$a = ints($argc); $b = ints(2); $a[] = 9; echo json_encode([$a, $b, $i]), "|";
$a = none($argc); $b = none(2); echo json_encode([$a, $b]), "|";
$a = texts($argc); $b = texts(2); echo json_encode([$a, $b]), "|";
$a = nested($argc); $b = nested(2); echo json_encode([$a, $b]), "|";
$a = nulls($argc); $b = nulls(2); echo json_encode([$a, $b]);
"#,
        "[[1,1,9],[1,1,2],[1,1,2]]|[[1],[1,2]]|[[\"a\",\"v1\"],[\"a\",\"v1\",\"v2\"]]|[[[1],[1]],[[1],[1],[2]]]|[[1],[1,2]]",
    );
}

/// A body that only returns the global sees the elements written anywhere else.
#[test]
fn test_returned_global_array_written_elsewhere() {
    assert_clean(
        r#"
$a = [1]; $b = [1]; $c = [1]; $d = [1]; $e = [1];
class Log {
    public static function add(int $q): void { global $a; $a[] = $q; }
    public static function all() { global $a; return $a; }
}
function readB() { global $b; return $b; }
function pushC(int $q): void { global $c; array_push($c, $q); }
function readC() { global $c; $copy = $c; return $copy; }
function aliasD(int $q): void { global $d; $r = &$d; $r[] = $q; }
function readD() { global $d; return $d; }
function writeE(int $q): void { $GLOBALS["e"][] = $q; }
function readE() { global $e; return $e; }
Log::add($argc); $x = Log::all(); Log::add(3); echo json_encode([$x, Log::all()]), "|";
$b[] = $argc; $x = readB(); $b[] = 3; echo json_encode([$x, readB()]), "|";
pushC($argc); $x = readC(); pushC(3); echo json_encode([$x, readC()]), "|";
aliasD($argc); $x = readD(); aliasD(3); echo json_encode([$x, readD()]), "|";
writeE($argc); $x = readE(); writeE(3); echo json_encode([$x, readE()]);
"#,
        "[[1,1],[1,1,3]]|[[1,1],[1,1,3]]|[[1,1],[1,1,3]]|[[1,1],[1,1,3]]|[[1,1],[1,1,3]]",
    );
}

/// A global only assigned as a whole keeps its element type, also when an unrelated local of
/// another function shares its name and is appended to.
#[test]
fn test_whole_assigned_global_array_keeps_its_element_type() {
    assert_clean(
        r#"
class P { public int $n = 3; public function get(): int { return $this->n; } }
$g = [new P, new P];
function unrelated(): int { $g = []; $g[] = 1; return count($g); }
function all() { global $g; return $g; }
function second(): P { return all()[1]; }
echo second()->get() + unrelated();
"#,
        "4",
    );
}

/// A result inferred as keyed is still a packed array until the keyed write runs.
#[test]
fn test_returned_packed_array_with_keyed_result_type() {
    assert_clean(
        r#"
class P { public int $n = 3; }
$g = [1, 2]; $t = ["p", "q"]; $o = [new P]; $c = [1, 2];
function ints(int $q) { global $g; if ($q > 1) { $g["n"] = $q; } return $g; }
function texts(int $q) { global $t; if ($q > 1) { $t["n"] = "r" . $q; } return $t; }
function objects(int $q) { global $o; if ($q > 1) { $o["n"] = new P; } return $o; }
function bump() { global $c; $c[1]++; return $c; }
function fixed(int $q) { static $s = []; $s[] = $q; if ($q > 1) { $s["n"] = $q; } return $s; }
$x = ints($argc); $x["z"] = 5; echo json_encode([$x, ints(2), $x["z"] + $x[1]]), "|";
$x = texts($argc); echo $x[0], strlen($x[1]), json_encode(texts(2)), "|";
echo objects($argc)[0]->n, objects(2)["n"]->n, objects(2)[0]->n, "|";
bump(); echo json_encode(bump()), "|";
$x = fixed($argc); echo json_encode([$x, fixed(2)]);
"#,
        "[{\"0\":1,\"1\":2,\"z\":5},{\"0\":1,\"1\":2,\"n\":2},7]|p1{\"0\":\"p\",\"1\":\"q\",\"n\":\"r2\"}|333|[1,4]|[[1],{\"0\":1,\"1\":2,\"n\":2}]",
    );
}
