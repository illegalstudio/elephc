//! Purpose:
//! Regression tests for program globals reached by reference: by-reference arguments,
//! by-reference `foreach`, closure captures and top-level `$r = &$g`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A global's value lives in its symbol, not in a frame slot. Before the fix each of these forms
//!   worked on a detached copy, or replaced the global with an empty array, without an error.
//! - The globals are read back by another function, so a change that only reached the frame of the
//!   function that made it is caught.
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

/// A callee appends to, writes into, keys, replaces and swaps the global arrays it is passed.
#[test]
fn test_global_array_by_reference_argument() {
    assert_clean(
        r#"
$i = [1]; $s = ["a"]; $k = ["a" => 1]; $r = [1]; $x = [1]; $y = [2, 3]; $n = null;
class C {
    public function add(array &$z, int $q): void { $z[] = $q; }
    public static function put(array &$z, int $q): void { $z[0] = $q; }
}
function text(array &$z, string $q): void { $z[] = $q; }
function keyed(array &$z, string $q): void { $z[$q] = 5; }
function replace(array &$z): void { $z = ["new", 7]; }
function swap(array &$a, array &$b): void { $t = $a; $a = $b; $b = $t; }
function create(?array &$z): void { $z[] = 1; }
function show() { global $i, $s, $k, $r, $x, $y, $n; return json_encode([$i, $s, $k, $r, $x, $y, $n]); }
function change(int $q): void {
    global $i, $s, $k, $r, $x, $y, $n;
    $before = $i;
    (new C)->add($i, $q); C::put($i, $q + 10);
    text($s, "v" . $q); keyed($k, "n" . $q); replace($r); swap($x, $y); create($n);
    echo json_encode($before), "|";
}
change($argc); echo show(), "|"; change(2); echo show();
"#,
        "[1]|[[11,1],[\"a\",\"v1\"],{\"a\":1,\"n1\":5},[\"new\",7],[2,3],[1],[1]]|[11,1]|[[12,1,2],[\"a\",\"v1\",\"v2\"],{\"a\":1,\"n1\":5,\"n2\":5},[\"new\",7],[1],[2,3],[1,1]]",
    );
}

/// A callee replaces the object a global holds, and other readers see the new object.
#[test]
fn test_global_object_by_reference_argument_is_replaced() {
    assert_clean(
        r#"
class P { public int $n = 1; }
$g = new P;
function renew(P &$z, int $q): void { $old = $z->n; $z = new P; $z->n = $old + $q; }
function h(int $q): void { global $g; renew($g, $q); }
function read() { global $g; return $g->n; }
h($argc); h(5); renew($g, 10); echo read();
"#,
        "17",
    );
}

/// The global keeps what the callee wrote before it threw, and two parameters can share it.
#[test]
fn test_global_array_reference_argument_aliases_and_exceptions() {
    assert_clean(
        r#"
$g = [1]; $h = [5];
function fail(array &$z, int $q): void { $z[] = $q; throw new Exception("e"); }
function both(array &$a, int $n, array &$b): void { $a[] = $n; $b[] = $n; }
function inner(array &$z, int $q): void { $z[] = $q; }
function outer(array &$z, int $q): void { global $g; inner($z, $q); $g[] = $q; }
function read() { global $g, $h; return json_encode([$g, $h]); }
function run(int $q): void {
    global $g, $h;
    try { fail($g, $q); } catch (Exception $e) { echo $e->getMessage(); }
    both($h, $q, $h); both(b: $h, n: 4, a: $g); outer($g, 6);
}
run($argc); run(2); echo read();
"#,
        "ee[[1,1,4,6,6,2,4,6,6],[5,1,1,4,2,2,4]]",
    );
}

/// A function that only returns the global sees elements written through a reference parameter.
#[test]
fn test_returned_global_array_written_through_reference_argument() {
    assert_clean(
        r#"
$g = [1];
function add(array &$z, int $q): void { $z[] = $q; }
function write(int $q): void { global $g; add($g, $q); }
function read() { global $g; return $g; }
write($argc); $a = read(); write(3); echo json_encode([$a, read()]);
"#,
        "[[1,1],[1,1,3]]",
    );
}

/// By-reference loops change the global from a function and from the top level.
#[test]
fn test_by_reference_foreach_over_global_array() {
    assert_clean(
        r#"
$i = [1, 2]; $s = ["a", "b"]; $k = ["a" => 1, "b" => 2]; $n = [[1], [2]]; $t = [1, 2]; $d = ["k" => [1, 2]];
function loops(): void {
    global $i, $s, $k, $n, $d;
    $copy = $i;
    foreach ($i as &$v) { $v = $v * 2; if ($v > 90) { break; } } unset($v);
    foreach ($s as &$w) { $w .= "x"; } unset($w);
    foreach ($k as $key => &$m) { $m = $key . $m; } unset($m);
    foreach ($n as &$row) { $row[] = 9; } unset($row);
    foreach ($d["k"] as &$e) { $e++; } unset($e);
    echo json_encode($copy), "|";
}
function first() { global $i; foreach ($i as &$v) { return $v; } return 0; }
function show() { global $i, $s, $k, $n, $t, $d; return json_encode([$i, $s, $k, $n, $t, $d]); }
foreach ($t as &$v) { $v = $v + $argc; } unset($v);
loops(); loops(); echo first(), show();
"#,
        "[1,2]|[2,4]|4[[4,8],[\"axx\",\"bxx\"],{\"a\":\"aa1\",\"b\":\"bb2\"},[[1,9,9],[2,9,9]],[2,3],{\"k\":[3,4]}]",
    );
}

/// A closure's by-reference capture and a top-level alias share the global's storage.
#[test]
fn test_global_reference_capture_and_top_level_alias() {
    assert_clean(
        r#"
$c = [1]; $a = [1]; $n = 1;
function capture(): void { global $c, $fresh; $f = function () use (&$c, &$fresh) { $c[] = 7; $fresh[] = 1; }; $f(); $f(); }
function show() { global $c, $a, $n, $fresh; return json_encode([$c, $a, $n, $fresh]); }
function setN(int $q): void { global $n; $n = $q; }
capture();
$top = function () use (&$c) { $c[] = 8; }; $top();
$r = &$a; $r[] = 2; $a[] = 3; sort($r);
$m = &$n; $m = $m + $argc; echo $n; setN(9); echo $m, "|";
echo count($r), show();
"#,
        "29|3[[1,7,7,8],[1,2,3],9,[1,1]]",
    );
}

/// An array held by a `static` local is not replaced when it is passed by reference.
#[test]
fn test_static_array_by_reference_argument_keeps_earlier_elements() {
    assert_clean(
        r#"
function add(array &$z, int $q): void { $z[] = $q; }
function keep(int $q) { static $s = []; add($s, $q); return json_encode($s); }
echo keep($argc), keep(2), keep(3);
"#,
        "[1][1,2][1,2,3]",
    );
}

/// A raw scalar parameter cannot share the boxed cell of a global's element, so it is refused
/// instead of reading the cell's address as the value.
#[test]
fn test_global_array_element_to_scalar_reference_parameter_is_refused() {
    let source = "<?php $g = [1]; function inc(int &$z): void { $z++; } \
        function h(): void { global $g; inc($g[0]); } h(); echo $g[0];";
    assert!(
        compile_expect_type_error(source).contains("cannot bind typed by-reference storage"),
        "expected the by-reference storage diagnostic"
    );
}
