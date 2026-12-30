//! Purpose:
//! Regression tests for loop locals that enter holding an object or a closure and that the loop
//! may set to `null`: linked-list and tree cursors must stop at the null instead of running past it.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every loop is bounded by `$n < 9` or by its output, so a cursor that misses its `null` fails
//!   the comparison instead of hanging the suite.
//! - Every fixture asserts a clean heap summary: the cursor is a boxed cell whose previous occupant
//!   must be released on each step.
//! - Expected output was captured from PHP 8.3.

use crate::support::*;

/// A linked-list node class and `mk($n)`, which builds the list `$n, $n - 1, …, 1`.
const NODE: &str = r#"
class Node {
    public ?Node $next = null;
    public function __construct(public int $v) {}
    public function next(): ?Node { return $this->next; }
    public function v(): int { return $this->v; }
}
function mk(int $n): Node {
    $head = new Node($n);
    if ($n > 1) { $head->next = mk($n - 1); }
    return $head;
}
"#;

/// Runs `body` after [`NODE`] with heap debugging and asserts its stdout and a leak-free exit.
fn assert_clean_output(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php{NODE}{body}"));
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `while` and `for` walks end at the null, whether the step reads a property or calls a method.
#[test]
fn test_loop_object_cursor_stops_at_null() {
    assert_clean_output(
        r#"
function w(Node $h): string { $s = ""; $n = 0; $p = $h; while ($p !== null && $n < 9) { $n++; $s .= $p->v; $p = $p->next; } return $s . "|"; }
function f(Node $h): string { $s = ""; $n = 0; for ($p = $h; $p !== null && $n < 9; $p = $p->next()) { $n++; $s .= $p->v(); } return $s . "|"; }
function i(Node $h): string { $s = ""; $n = 0; $p = $h; while (isset($p) && $n < 9) { $n++; $s .= $p->v; $p = $p->next; } return $s . "|"; }
function b(Node $h): string { $s = ""; $p = $h; while (strlen($s) < 9) { if ($p === null) { break; } $s .= $p->v; $p = $p->next; } return $s . "|"; }
function param(Node $p): string { $s = ""; $n = 0; while ($p !== null && $n < 9) { $n++; $s .= $p->v; $p = $p->next; } return $s . "|"; }
echo w(mk(3)), f(mk(4)), i(mk(2)), b(mk(3)), param(mk(5));
$top = mk(3); $n = 0;
while ($top !== null && $n < 9) { $n++; echo $top->v; $top = $top->next; }
var_dump($top);
"#,
        "321|4321|21|321|54321|321NULL\n",
    );
}

/// The null is seen through `??`, `?->`, `?:`, a copy, and an emptied array.
#[test]
fn test_loop_object_cursor_sees_null_through_other_expressions() {
    assert_clean_output(
        r#"
function coalesce(Node $h) { $n = 0; $p = $h; while ($p !== null && $n < 9) { $n++; $p = $p->next ?? null; } return $n; }
function nullsafe(Node $h) { $n = 0; $p = $h; while ($p !== null && $n < 9) { $n++; $p = $p?->next; } return $n; }
function ternary(Node $h) { $n = 0; $p = $h; while ($p !== null && $n < 9) { $n++; $p = $p->v > 1 ? $p->next : null; } return $n; }
function copy_(Node $h) { $n = 0; $p = $h; while ($p !== null && $n < 9) { $n++; $q = $p->next ?? null; $p = $q; } return $n; }
function shift(Node $h) { $n = 0; $q = [$h, $h]; $p = $h; while ($p !== null && $n < 9) { $n++; $p = array_shift($q); } return $n; }
function element(Node $h) { $n = 0; $a = [$h, $h]; $p = $h; while ($p !== null && $n < 9) { $p = $a[$n++] ?? null; } return $n; }
echo coalesce(mk(4)), nullsafe(mk(4)), ternary(mk(4)), copy_(mk(4)), shift(mk(1)), element(mk(1));
"#,
        "444433",
    );
}

/// Reversal, a tree lookup, nested walks and a slow/fast pair keep the member accesses typed.
#[test]
fn test_loop_object_cursor_in_list_and_tree_algorithms() {
    assert_clean_output(
        r#"
class Tree { public ?Tree $l = null; public ?Tree $r = null; public function __construct(public int $k) {} }
function has(Tree $root, int $k): bool { $n = 0; $c = $root; while ($c !== null && $n < 9) { $n++; if ($c->k === $k) { return true; } $c = $k < $c->k ? $c->l : $c->r; } return $n > 8; }
function reverse(Node $h): ?Node { $n = 0; $prev = null; $c = $h; while ($c !== null && $n < 9) { $n++; $next = $c->next; $c->next = $prev; $prev = $c; $c = $next; } return $prev; }
function pairs(Node $h): int { $s = 0; for ($o = $h; $o !== null && $s < 99; $o = $o->next) { for ($i = $o; $i !== null && $s < 99; $i = $i->next) { $s += $i->v; } } return $s; }
function mid(Node $h) { $n = 0; $slow = $h; $fast = $h; while ($fast !== null && $fast->next !== null && $n < 9) { $n++; $slow = $slow->next; $fast = $fast->next->next; } return $slow->v; }
$t = new Tree(5); $t->l = new Tree(3); $t->r = new Tree(8); $t->l->r = new Tree(4);
foreach ([4, 8, 1, 6, 9] as $k) { echo has($t, $k) ? "y" : "n"; }
$n = 0;
for ($p = reverse(mk(4)); $p !== null && $n < 9; $p = $p->next) { $n++; echo $p->v; }
echo pairs(mk(4)), mid(mk(5));
"#,
        "yynnn1234203",
    );
}

/// The local still holds its object after a loop that never ran, and null after one that did.
#[test]
fn test_loop_object_local_after_zero_iterations() {
    assert_clean_output(
        r#"
function clear(Node $h, int $n) { $p = $h; for ($i = 0; $i < $n; $i++) { $p = null; } return $p === null ? "null" : "node" . $p->v; }
function skip(Node $h, int $n): string {
    $s = ""; $p = $h;
    for ($i = 0; $i < 4; $i++) { if ($p === null) { $s .= "-"; $p = $h; continue; } $s .= $p->v(); $p = $i < $n ? $h : null; }
    return $s;
}
echo clear(mk(2), 0), clear(mk(2), 1), skip(mk(7), 1), skip(mk(7), 9);
"#,
        "node2null77-77777",
    );
}

/// Interface-typed cursors, `static` cursors and closures follow the same rule.
#[test]
fn test_loop_null_reaches_interface_static_and_closure_locals() {
    assert_clean_output(
        r#"
interface Step { public function step(): ?Step; }
class First implements Step { public function step(): ?Step { return new Last; } }
class Last implements Step { public function step(): ?Step { return null; } }
function steps(Step $s): string { $o = ""; $n = 0; $p = $s; while ($p !== null && $n < 9) { $n++; $o .= get_class($p); $p = $p->step(); } return $o; }
function kept(): int { static $p; $p = mk(3); $n = 0; while ($p !== null && $n < 9) { $n++; $p = $p->next; } return $n; }
function calls(int $k): int { $c = fn(int $x): int => $x + $k; $n = 0; while ($c !== null) { $n = $c($n); if ($n > 5) { $c = null; } } return $n; }
echo steps(new First), kept(), kept(), calls(2);
"#,
        "FirstLast336",
    );
}
