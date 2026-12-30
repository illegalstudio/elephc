//! Purpose:
//! Verifies that a loop cursor that starts as an object sees the `null` that ends its list.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every program asserts a clean heap summary along with PHP's output.
//! - Each loop has an escape hatch that prints `LOOP`, so a cursor that misses the `null` fails
//!   the comparison instead of hanging the test.

use crate::support::*;

/// A list node, and a builder whose list counts down from `$n` to 1.
const NODE: &str = r#"<?php
class Node {
    public ?Node $next = null;
    public int $v = 3;
    public function after(): ?Node { return $this->next; }
    public function depth(): int {
        $n = 0;
        for ($p = $this; $p !== null; $p = $p->next) { if ($n++ > 50) { echo "LOOP"; break; } }
        return $n;
    }
}
function chain(int $n): Node {
    $head = new Node; $head->v = 1;
    for ($i = 2; $i <= $n; $i++) { $x = new Node; $x->v = $i; $x->next = $head; $head = $x; }
    return $head;
}
"#;

/// Asserts the output of a program using [`NODE`] and that it releases every heap block.
fn assert_clean(program: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{NODE}{program}"));
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {program}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {program}\n{}",
        out.stderr
    );
}

/// `for` and `while` cursors in functions end for a parameter, a copy of it and a `new` value.
#[test]
fn test_object_cursor_ends_in_functions() {
    assert_clean(
        r#"
function w(Node $f) { $n = 0; $p = $f; while ($p !== null) { $n++; $p = $p->next; if ($n > 50) { echo "LOOP"; break; } } return $n; }
function f() { $f = new Node; $n = 0; for ($p = $f; $p !== null; $p = $p->next) { $n += $p->v; if ($n > 50) { echo "LOOP"; break; } } return $n; }
function direct() { $n = 0; $p = new Node; while ($p !== null) { $n++; $p = $p->next; if ($n > 50) { echo "LOOP"; break; } } return $n; }
function param(Node $f) { $n = 0; while ($f !== null) { $n++; $f = $f->next; if ($n > 50) { echo "LOOP"; break; } } return $n; }
function param_for(Node $f) { $n = 0; for (; $f !== null; $f = $f->next) { $n += $f->v; if ($n > 50) { echo "LOOP"; break; } } return $n; }
echo w(new Node), " ", f(), " ", w(chain(4)), " ", direct(), " ", param(chain(5)), " ", param_for(chain(4)), "\n";
"#,
        "1 3 4 1 5 10\n",
    );
}

/// Instance and static methods, `$this` as the starting value included, end their cursors.
#[test]
fn test_object_cursor_ends_in_methods() {
    assert_clean(
        r#"
class Walk {
    public static function s(Node $f): int { $n = 0; for ($p = $f; $p !== null; $p = $p->next) { if ($n++ > 50) { echo "LOOP"; break; } } return $n; }
    public function m(Node $f): int { $n = 0; $p = $f; while ($p !== null) { $n += $p->v; $p = $p->after(); if ($n > 50) { echo "LOOP"; break; } } return $n; }
    public function k(): int { $n = 0; $p = new Node; while ($p) { $n++; $p = $p->next; if ($n > 50) { echo "LOOP"; break; } } return $n; }
}
$w = new Walk;
echo Walk::s(chain(4)), " ", $w->m(chain(5)), " ", $w->k(), " ", chain(6)->depth(), "\n";
"#,
        "4 15 1 6\n",
    );
}

/// Top-level cursors end, leave `null` behind, and stay visible to a function's `global`.
#[test]
fn test_object_cursor_ends_at_top_level() {
    assert_clean(
        r#"
$f = chain(3); $n = 0;
$p = $f; while ($p !== null) { echo $p->v; $p = $p->next; if ($n++ > 50) { echo "LOOP"; break; } }
for ($q = $f; $q !== null; $q = $q->next) { echo $q->v; if ($n++ > 50) { echo "LOOP"; break; } }
for ($r = new Node; $r !== null; $r = $r->next) { echo $r->v; if ($n++ > 50) { echo "LOOP"; break; } }
echo "\n"; var_dump($p, $q, $r);
function show() { global $g; echo $g === null ? "null" : $g->v, ","; }
$g = chain(2); while ($g !== null) { show(); $g = $g->next; if ($n++ > 50) { echo "LOOP"; break; } } show();
"#,
        "3213213\nNULL\nNULL\nNULL\n2,1,null,",
    );
}

/// Every spelling of the end test, `do … while`, and an assignment in the condition see the `null`.
#[test]
fn test_object_cursor_ends_for_every_condition_form() {
    assert_clean(
        r#"
function a(Node $f) { $n = 0; $p = $f; while (!is_null($p)) { $p = $p->next; if ($n++ > 50) { echo "LOOP"; break; } } return $n; }
function b(Node $f) { $n = 0; $p = $f; while (isset($p)) { $p = $p->next; if ($n++ > 50) { echo "LOOP"; break; } } return $n; }
function c(Node $f) { $n = 0; $p = $f; while ($p instanceof Node) { $p = $p->after(); if ($n++ > 50) { echo "LOOP"; break; } } return $n; }
function d(Node $f) { $n = 0; $p = $f; while (true) { if ($p === null) { break; } $p = $p->next; if ($n++ > 50) { echo "LOOP"; break; } } return $n; }
function e(Node $f) { $n = 0; $p = $f; while (($p = $p->next) !== null) { if ($n++ > 50) { echo "LOOP"; break; } } return $n; }
function g(Node $f) { $n = 0; $p = $f; do { $p = $p->next; if ($n++ > 50) { echo "LOOP"; break; } } while ($p !== null); return $n; }
echo a(chain(4)), b(chain(4)), c(chain(4)), d(chain(4)), e(chain(4)), g(chain(4)), "\n";
"#,
        "444434\n",
    );
}

/// Nested cursors, `continue`, `finally`, `static` cursors and list reversal keep their values.
#[test]
fn test_object_cursor_through_nested_control_flow() {
    assert_clean(
        r#"
function nest(Node $f) { $n = 0; for ($i = 0; $i < 3; $i++) { for ($p = $f; $p !== null; $p = $p->next) { for ($q = $p; $q !== null; $q = $q->next) { if ($n++ > 500) { return "LOOP"; } } } } return $n; }
function skip(Node $f) { $n = 0; $p = $f; while ($p !== null) { $c = $p; $p = $p->next; if ($c->v == 2) { continue; } $n += $c->v; if ($n > 50) { return "LOOP"; } } return $n; }
function fin(Node $f) { $n = 0; $p = $f; while ($p !== null) { try { if ($p->v == 2) { throw new Exception("t"); } $n += $p->v; } catch (Exception $e) { $n += 100; } finally { $p = $p->next; } if ($n > 500) { return "LOOP"; } } return $n; }
function kept(Node $f) { static $p; $p = $f; $n = 0; while ($p !== null) { $n += $p->v; $p = $p->next; if ($n > 50) { return "LOOP"; } } return $n; }
function rev(Node $h): Node { $prev = null; $cur = $h; while ($cur !== null) { $nx = $cur->next; $cur->next = $prev; $prev = $cur; $cur = $nx; } return $prev; }
echo nest(chain(4)), " ", skip(chain(4)), " ", fin(chain(4)), " ", kept(chain(4)), " ", kept(chain(2)), " ", rev(chain(5))->depth(), "\n";
"#,
        "30 8 108 10 3 5\n",
    );
}

/// A `null` that a middle iteration stores is read back by the next one, in `foreach` too.
#[test]
fn test_null_into_object_local_reaches_next_iteration() {
    assert_clean(
        r#"
function toggle(Node $f, int $k) { $p = $f; $o = ""; for ($i = 0; $i < $k; $i++) { $o .= $p === null ? "N" : "F"; $p = $p === null ? $f : null; } return $o . ($p === null ? "N" : "F"); }
function each(Node $f, array $a) { $p = $f; $o = ""; foreach ($a as $i) { $o .= $p === null ? "N" : $p->v; $p = $p === null ? null : $p->next; } return $o; }
function unpack_it(Node $f) { $p = $f; $o = ""; $q = [[1, null], [2, $f], [3, null]]; for ($i = 0; $i < 3; $i++) { $o .= $p === null ? "N" : "F"; [$z, $p] = $q[$i]; } return $o; }
echo toggle(chain(1), 0), " ", toggle(chain(1), 4), " ", each(chain(2), [1, 2, 3, 4]), " ", unpack_it(chain(1)), "\n";
"#,
        "F FNFNF 21NN FNF\n",
    );
}

/// A `foreach` source that the body sets to `null` is iterated to the end and then reads `null`.
#[test]
fn test_foreach_source_nulled_by_body_keeps_iterating() {
    assert_clean(
        r#"
function gen() { yield 1; yield 2; }
function obj() { $a = new ArrayIterator([4, 5, 6]); foreach ($a as $v) { echo $v, $a === null ? "N" : "O"; $a = null; } var_dump($a); }
function gens() { $g = gen(); foreach ($g as $v) { echo $v, $g === null ? "N" : "O"; $g = null; } var_dump($g); }
obj(); gens();
$t = gen(); foreach ($t as $v) { echo $v; $t = null; } var_dump($t);
"#,
        "4O5N6NNULL\n1O2NNULL\n12NULL\n",
    );
}
