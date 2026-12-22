//! Purpose:
//! Exercises local strings lent to calls without a copy and in-place appends of compound right
//! sides, including every shape that must keep the copying path.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Inputs depend on `$argc`, so nothing is folded; expected output is php's for `$argc == 1`.
//! - Heap debug proves no lent buffer is released twice, leaked or written under a borrow.

use crate::support::*;

/// Runs `source` in both optimizer modes and requires php's output and a clean heap.
fn assert_clean_in_both_modes(source: &str, expected: &str) {
    for optimized in [false, true] {
        let run = || compile_and_run_with_heap_debug(source);
        let out = if optimized { run() } else { without_ir_opt(run) };
        assert_eq!(out.stdout, expected, "--ir-opt={optimized}: {}", out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "--ir-opt={optimized}: {}", out.stderr);
    }
}

/// Lent strings survive reassignment, by-reference siblings, generators, closures and throws.
#[test]
fn test_borrowed_string_arguments_keep_value_semantics() {
    let source = r#"<?php
function len(string $s, int $p): int { return strlen($s) + $p; }
function same(string $s, int $p): string { return $s; }
function mutate(string $s, int $p): string { $s .= "-m"; return $s; }
function both(string &$a, string $b): string { $a = $a . "w"; return $b . "/" . $a; }
function two(string $a, string $b): string { return $a . "," . $b; }
function gen(string $s) { yield 1; yield $s; }
function fail(string $s, int $p): void { throw new RuntimeException($s . $p); }
final class Box { private string $v = ""; public function __construct(string $v, int $p = 0) { $this->v = $v . ""; } public function get(): string { return $this->v; } }
function keep(string $s, int $p): Closure { return function () use ($s) { return $s; }; }
function scan(string $s): string {
    $pos = 0;
    $out = "";
    while (($p = strpos($s, ";", $pos)) !== false) {
        $out .= "[" . substr($s, $pos, $p - $pos) . "]";
        $pos = $p + 1;
    }
    return $out;
}
function run(int $argc): void {
    $s = str_repeat("ab;", $argc + 1);
    $p = $argc > 5 ? "x" : 1;
    echo scan($s), "\n";
    echo len($s, $p), " ", same($s, $p), " ", mutate($s, $p), " ", $s, "\n";
    $r = same($s, $p);
    $s = "new" . $argc;
    echo $r, " ", $s, "\n";
    echo two($s, $s = "after" . $argc), " ", $s, "\n";
    echo two(b: $s, a: $s .= "+"), " ", $s, "\n";
    echo both($s, $s), " ", $s, "\n";
    $g = gen($s);
    $k = keep($s, $p);
    $b = new Box($s, $p);
    $s = str_repeat("q", $argc + 3);
    foreach ($g as $v) { echo $v, ";"; }
    echo $k(), ";", $b->get(), ";", $s, "\n";
    for ($i = 0; $i < 3; $i++) {
        try { fail($s, $p); } catch (RuntimeException $e) { echo $e->getMessage(), ";"; }
    }
    echo "\n", trim($s), rtrim($s), substr($s, $p), str_replace("q", "r", $s), strlen($s), "\n";
}
run($argc);
"#;
    let expected = concat!(
        "[ab][ab]\n",
        "7 ab;ab; ab;ab;-m ab;ab;\n",
        "ab;ab; new1\n",
        "new1,after1 after1\n",
        "after1+,after1 after1+\n",
        "after1+/after1+w after1+w\n",
        "1;after1+w;after1+w;after1+w;qqqq\n",
        "qqqq1;qqqq1;qqqq1;\n",
        "qqqqqqqqqqqrrrr4\n",
    );
    assert_clean_in_both_modes(source, expected);
}

/// Compound right sides of `.=` produce php's bytes, whether or not they append in place.
#[test]
fn test_compound_string_append_keeps_php_semantics() {
    let source = r#"<?php
function tag(int $n): string { return "<" . $n . ">"; }
function cat(string $x): string { return $x . "!"; }
function boom(int $n): string { throw new RuntimeException("boom" . $n); }
final class Named { public function __construct(private int $n) {} public function __toString(): string { return "N" . $this->n; } }
function run(int $argc): void {
    $s = "a" . $argc;
    for ($i = 0; $i < 4; $i++) { $s .= "item" . ($i + $argc) . ";"; }
    echo $s, "\n";
    $s .= tag($argc);
    $s .= $argc + 1;
    $s .= $argc / 4;
    $s .= $argc > 0;
    $s .= null;
    $s .= new Named($argc);
    $s .= $argc > 0 ? tag(2) : "no";
    echo $s, "\n";
    $t = "x" . $argc;
    $t .= $t;
    echo $t, "\n";
    $t .= cat($t);
    echo $t, "\n";
    $t .= substr($t, 0, 3);
    echo $t, "\n";
    $t .= rtrim($t);
    echo $t, "\n";
    $t .= ($t = "x" . $argc);
    echo $t, "\n";
    $t .= "-" . strlen($t);
    echo $t, "\n";
    try { $t .= "never" . boom($argc); } catch (RuntimeException $e) { echo $e->getMessage(), " "; }
    echo $t, "\n";
    $u = "u";
    $ref = &$u;
    $u .= "v" . $argc;
    echo $u, $ref, "\n";
    $n = $argc;
    $n .= "s" . $argc;
    echo $n, "\n";
    $arr = ["k" . $argc];
    $arr[0] .= "z" . $argc;
    echo $arr[0], "\n";
    $w = "0123456789" . $argc;
    $w .= "[" . $w[1] . "]";
    echo $w, "\n";
    $grow = "";
    for ($i = 0; $i < 200; $i++) { $grow .= tag($i) . "," . ($i * 2); }
    echo strlen($grow), " ", substr($grow, -20), "\n";
}
run($argc);
"#;
    let expected = concat!(
        "a1item1;item2;item3;item4;\n",
        "a1item1;item2;item3;item4;<1>20.251N1<2>\n",
        "x1x1\n",
        "x1x1x1x1!\n",
        "x1x1x1x1!x1x\n",
        "x1x1x1x1!x1xx1x1x1x1!x1x\n",
        "x1x1\n",
        "x1x1-4\n",
        "boom1 x1x1-4\n",
        "uv1uv1\n",
        "1s1\n",
        "k1z1\n",
        "01234567891[1]\n",
        "1635 94<198>,396<199>,398\n",
    );
    assert_clean_in_both_modes(source, expected);
}

/// A callee writing a global or static it was handed never disturbs the string it borrowed.
#[test]
fn test_borrowed_string_arguments_never_borrow_shared_storage() {
    let source = r#"<?php
function w(string $a, int $p): string { $GLOBALS['s'] = str_repeat("z", 8); return $a . $p; }
function g(string $a, int $p): string { global $t; $t = str_repeat("y", 8); return $a . $p; }
function sv(int $d): string { static $st = "seed"; if ($d > 0) { return $st . "|" . rec($st, $d); } return "end"; }
function rec(string $a, int $d): string { $r = sv($d - 1); return $a . $r; }
$s = str_repeat("a", $argc + 4);
$t = str_repeat("b", $argc + 4);
echo w($s, $argc), " ", $s, "\n";
echo g($t, $argc), " ", $t, "\n";
echo sv($argc + 1), "\n";
"#;
    let expected = concat!(
        "aaaaa1 zzzzzzzz\n",
        "bbbbb1 yyyyyyyy\n",
        "seed|seedseed|seedend\n",
    );
    assert_clean_in_both_modes(source, expected);
}

/// A concat whose right side assigns the plain variable on its left reads the new value.
#[test]
fn test_concat_reads_a_variable_its_right_side_assigned() {
    let source = r#"<?php
function run(int $argc): void {
$t = str_repeat("x1", $argc+3);
$t .= ($t = "y" . $argc);
echo $t, "\n";
$u = str_repeat("x1", $argc+3);
$v = $u . ($u = "y" . $argc);
echo $v, "\n";
}
run($argc);
"#;
    let expected = concat!(
        "y1y1\n",
        "y1y1\n",
    );
    assert_clean_in_both_modes(source, expected);
}
