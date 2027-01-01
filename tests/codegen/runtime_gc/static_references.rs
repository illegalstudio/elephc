//! Purpose:
//! Regression tests for `static` locals used by reference: aliases, by-reference arguments and
//! loops, closure captures, in-place array functions, by-reference returns and `unset`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A static's value lives in a symbol, not in a frame slot. Before the fix most of these forms
//!   changed a detached copy, read the frame slot as a value and crashed, or did not compile.
//! - Each function runs at least twice, so a change that did not outlive the call is caught.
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

/// `$r = &$static` shares scalars, arrays, hashes and objects, whichever name is written.
#[test]
fn test_static_alias_keeps_every_kind_of_value() {
    assert_clean(
        r#"
class P { public int $n = 1; }
function ints(int $q) { static $g = 1; $r = &$g; $r += $q; $g++; return $g . "," . $r; }
function over() { static $g = PHP_INT_MAX; $r = &$g; $r++; return is_float($g) ? "float" : "int"; }
function texts(string $q) { static $g = "a"; $r = &$g; $r .= $q; return $g; }
function halves() { static $g = 1; $r = &$g; $r = $g / 2; return $g; }
function kinds() { static $g = 1; $r = &$g; $old = $g; $r = $old === 1 ? null : [$old]; return json_encode($old); }
function lists(int $q) { static $g = [1]; $r = &$g; $copy = $g; $r[] = $q; return json_encode([$copy, $g]); }
function maps() { static $g = ["a" => 1]; $r = &$g; $r["b" . count($g)] = 2; return json_encode($g); }
function objects() { static $g = null; $r = &$g; if ($g === null) { $r = new P; } $r->n++; return $g->n; }
function nested() { static $g = ["k" => ["x" => 1]]; $r = &$g["k"]; $r["y" . count($r)] = 2; return json_encode($g); }
for ($i = 0; $i < 3; $i++) {
    echo ints($argc), texts("b"), halves(), kinds(), lists($argc), maps(), objects(), nested(), "\n";
}
echo over(), over();
"#,
        "3,3ab0.51[[1],[1,1]]{\"a\":1,\"b1\":2}2{\"k\":{\"x\":1,\"y1\":2}}\n5,5abb0.25null[[1,1],[1,1,1]]{\"a\":1,\"b1\":2,\"b2\":2}3{\"k\":{\"x\":1,\"y1\":2,\"y2\":2}}\n7,7abbb0.125[null][[1,1,1],[1,1,1,1]]{\"a\":1,\"b1\":2,\"b2\":2,\"b3\":2}4{\"k\":{\"x\":1,\"y1\":2,\"y2\":2,\"y3\":2}}\nfloatfloat",
    );
}

/// Rebinding, unsetting and binding two statics together affect the names, not the stored values.
#[test]
fn test_static_reference_rebinding_and_unset() {
    assert_clean(
        r#"
function other() { static $g = 1; $x = 5; $seen = $g; $g = &$x; $x++; return $seen . $g; }
function pair() { static $a = 1; static $b = 5; $b = &$a; $b++; return $a . $b; }
function drop() { static $g = [1]; $r = &$g; $r[] = 2; unset($g); $r[] = 3; return json_encode($r); }
function gone() { static $g = [1]; $g[] = 2; $n = count($g); unset($g); return $n . (isset($g) ? "y" : "n"); }
function turns(int $q) { static $g = []; $r = &$g; $r[] = $q; if ($q > 0) { turns($q - 1); } return json_encode($r); }
function looped() { for ($i = 0; $i < 3; $i++) { static $g = [1]; $r = &$g; $r[] = $i; } return json_encode($g); }
for ($i = 0; $i < 2; $i++) { echo other(), pair(), drop(), gone(), turns($argc), looped(), "\n"; }
"#,
        "1622[1,2,3]2n[1,0][1,0,1,2]\n1633[1,2,3,2,3]3n[1,0,1,0][1,0,1,2,0,1,2]\n",
    );
}

/// By-reference parameters of every storage kind receive the static itself.
#[test]
fn test_static_by_reference_arguments() {
    assert_clean(
        r#"
class P { public int $n = 1; }
class C { public function add(array &$z, int $q): void { $z[] = $q; } }
function inc(int &$z): void { $z++; }
function half(float &$z): void { $z /= 2; }
function flip(bool &$z): void { $z = !$z; }
function grow(string &$z): void { $z .= "x"; }
function any(mixed &$z): void { $z = is_int($z) ? [$z] : 7; }
function maybe(?array &$z): void { $z[] = 1; }
function renew(P &$z): void { $n = $z->n; $z = new P; $z->n = $n + 1; }
function replace(array &$z): void { $z = ["n" => count($z), "old" => $z]; }
function swap(array &$a, array &$b): void { $t = $a; $a = $b; $b = $t; }
function fail(array &$z): void { $z[] = 1; throw new Exception("e"); }
function all(int $q) {
    static $i = 1, $f = 8.0, $b = true, $s = "s", $m = 3, $u = null, $l = [1], $r = [1], $x = [1], $y = [2, 3], $e = [];
    static $p = new P;
    inc($i); half($f); flip($b); grow($s); any($m); maybe($u); (new C)->add($l, $q); replace($r); swap($x, $y); renew($p);
    try { fail($e); } catch (Exception $caught) { echo $caught->getMessage(); }
    return json_encode([$i, $f, $b, $s, $m, $u, $l, $r, $x, $y, $e, $p->n]);
}
echo all($argc), all(2), all(3);
"#,
        "e[2,4,false,\"sx\",[3],[1],[1,1],{\"n\":1,\"old\":[1]},[2,3],[1],[1],2]e[3,2,true,\"sxx\",7,[1,1],[1,1,2],{\"n\":2,\"old\":{\"n\":1,\"old\":[1]}},[1],[2,3],[1,1],3]e[4,1,false,\"sxxx\",[7],[1,1,1],[1,1,2,3],{\"n\":2,\"old\":{\"n\":2,\"old\":{\"n\":1,\"old\":[1]}}},[2,3],[1],[1,1,1],4]",
    );
}

/// By-reference loops change the stored elements, also when the loop ends early.
#[test]
fn test_by_reference_foreach_over_static() {
    assert_clean(
        r#"
function ints() { static $g = [1, 2]; foreach ($g as &$v) { $v = $v * 2; } unset($v); return json_encode($g); }
function texts() { static $g = ["a", "b"]; foreach ($g as &$v) { $v .= "x"; } unset($v); return json_encode($g); }
function maps() { static $g = ["a" => 1, "b" => 2]; foreach ($g as $k => &$v) { $v = $k . $v; } unset($v); return json_encode($g); }
function rows() { static $g = [[1], [2]]; foreach ($g as &$v) { $v[] = 3; } unset($v); return json_encode($g); }
function inner() { static $g = ["k" => [1, 2]]; foreach ($g["k"] as &$v) { $v++; } unset($v); return json_encode($g); }
function late() { static $g = []; $g[] = 1; foreach ($g as &$v) { $v = $v * 2; } unset($v); return json_encode($g); }
function first() { static $g = [1, 2]; foreach ($g as &$v) { $v++; return $v; } return 0; }
for ($i = 0; $i < $argc + 1; $i++) { echo ints(), texts(), maps(), rows(), inner(), late(), first(), "\n"; }
"#,
        "[2,4][\"ax\",\"bx\"]{\"a\":\"a1\",\"b\":\"b2\"}[[1,3],[2,3]]{\"k\":[2,3]}[2]2\n[4,8][\"axx\",\"bxx\"]{\"a\":\"aa1\",\"b\":\"bb2\"}[[1,3,3],[2,3,3]]{\"k\":[3,4]}[4,2]3\n",
    );
}

/// Captures, array literals, properties, generators and methods share the persistent value.
#[test]
fn test_static_reference_captures_and_containers() {
    assert_clean(
        r#"
class B { public $p; }
class C { public function hits() { static $n = [0]; $r = &$n; $r[0]++; return $r[0]; } }
class D extends C {}
function counter() { static $n = 0; return function () use (&$n) { return ++$n; }; }
function listed() { static $g = [1]; $a = ["k" => &$g]; $a["k"][] = 2; return json_encode($g); }
function held() { static $g = [1]; $b = new B; $b->p = &$g; $b->p[] = 2; return json_encode($g); }
function steps() { static $n = 1; $r = &$n; $r++; yield $n; $r++; yield $n; }
$a = counter(); echo $a(), $a(); $b = counter(); echo $b(), $a(), "|";
echo listed(), listed(), held(), held(), "|";
foreach (steps() as $v) { echo $v; break; }
foreach (steps() as $v) { echo $v; }
echo "|", (new C)->hits(), (new D)->hits(), (new C)->hits();
"#,
        "1234|[1,2][1,2,2][1,2][1,2,2]|234|123",
    );
}

/// Builtins that change their array argument in place work on a static.
#[test]
fn test_in_place_array_functions_on_static() {
    assert_clean(
        r#"
function sorted(int $q) { static $g = [3, 1]; sort($g); $g[] = $q; return implode(",", $g); }
function keyed() { static $g = ["b" => 1, "a" => 2]; ksort($g); $g["0" . count($g)] = 3; return json_encode($g); }
function queue(int $q) { static $g = []; array_push($g, $q); array_unshift($g, 9); return array_pop($g) . count($g); }
function walked() { static $g = [1, 2]; array_walk($g, function (&$v, $k) { $v = $v * 2; }); return json_encode($g); }
function ordered() { static $g = [1, 2, 3]; usort($g, fn($a, $b) => $b <=> $a); array_shift($g); return json_encode($g); }
function total(): array { static $g = [2, 1]; sort($g); $g[] = 4; return $g; }
for ($i = 0; $i < 2; $i++) { echo sorted($argc), keyed(), queue($i), walked(), ordered(), array_sum(total()), "\n"; }
$sum = 0; foreach (total() as $v) { $sum += $v; } echo $sum + total()[0];
"#,
        "1,3,1{\"a\":2,\"b\":1,\"02\":3}01[2,4][2,1]7\n1,1,3,1{\"02\":3,\"a\":2,\"b\":1,\"03\":3}12[4,8][1]11\n16",
    );
}

/// A by-reference function hands out the static itself, scalar, object or array.
#[test]
fn test_static_returned_by_reference() {
    assert_clean(
        r#"
class R { public int $n = 1; public static function &all() { static $g = [1]; return $g; } }
function &number() { static $g = 1; return $g; }
function &object() { static $g = null; if ($g === null) { $g = new R; } return $g; }
function &map() { static $g = ["a" => 1]; return $g; }
$a = &number(); $a = 7; $b = &number(); $b++; echo $a, number(), "|";
$o = &object(); $o->n = 5; echo object()->n, "|";
$l = &R::all(); $l[] = 2; $m = &map(); $m["b"] = 2; echo json_encode([R::all(), map()]);
"#,
        "88|5|[[1,2],{\"a\":1,\"b\":2}]",
    );
}

/// An element passed by reference reaches the stored array, whether the parameter shares a raw
/// scalar or a boxed value.
#[test]
fn test_static_element_by_reference_arguments() {
    assert_clean(
        r#"
function inc(int &$p): void { $p++; }
function ap(string &$p): void { $p .= "x"; }
function add(array &$z, int $q): void { $z[] = $q; }
function un(&$z): void { $z .= "u"; }
function ints() { static $g = [4]; inc($g[0]); return json_encode($g); }
function texts() { static $g = ["a"]; ap($g[0]); return json_encode($g); }
function lists(int $q) { static $g = [[1]]; add($g[0], $q); return json_encode($g); }
function maps(int $q) { static $g = ["k" => [1]]; $r = &$g; add($g["k"], $q); return json_encode($r); }
function boxed() { static $g = ["a"]; un($g[0]); return json_encode($g); }
for ($i = 0; $i < 2; $i++) { echo ints(), texts(), lists($argc), maps($argc), boxed(), "\n"; }
"#,
        "[5][\"ax\"][[1,1]]{\"k\":[1,1]}[\"au\"]\n[6][\"axx\"][[1,1,1]]{\"k\":[1,1,1]}[\"auu\"]\n",
    );
}

/// A scalar parameter cannot share a boxed element, so that is a compile error instead of a null.
/// The array is boxed by a reference to the static, or to a plain local.
#[test]
fn test_boxed_element_for_scalar_reference_parameter_is_refused() {
    for body in [
        "static $g = [4]; $r = &$g; inc($g[0]); return $g;",
        "static $g = [4]; $r = &$g; inc($r[0]); return $g;",
        "static $g = [4]; inc($g[0]); add($g); return $g;",
        "static $g = [4, 3]; sort($g); inc($g[0]); return $g;",
        "$g = [4]; $f = function () use (&$g) { $g[] = 1; }; $f(); inc($g[0]); return $g;",
    ] {
        let source = format!(
            "<?php function inc(int &$p) {{ $p++; }} function add(array &$z) {{ $z[] = 1; }} \
             function h() {{ {body} }} echo count(h());"
        );
        let message = compile_cli_file_with_flags_expect_failure(&source, &[]);
        assert!(message.contains("cannot bind to the `int`"), "{message}\nbody: {body}");
    }
}
