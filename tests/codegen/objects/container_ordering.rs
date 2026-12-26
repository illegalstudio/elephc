//! Purpose:
//! Verifies `<`, `<=`, `>`, `>=` and `<=>` between two objects and between two arrays, the
//! notice of an object beside a number, and `sort()` over object and array elements.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected output of every fixture is the output of the PHP interpreter, except for the
//!   cyclic graphs, where PHP stops with the same message as a fatal error.
//! - The value matrix and the enum cases follow php-src's `Zend/tests/compare_003.phpt`,
//!   `compare_004.phpt` and `Zend/tests/enum/comparison.phpt`.

use crate::support::*;

/// Objects compare their properties in declaration order; arrays compare their size, then their
/// elements by key. Different classes, missing keys and NAN are not comparable.
#[test]
fn test_containers_order_by_their_elements() {
    let source = r#"<?php
class P { public $a; protected $b; private $c; function __construct($a, $b = 0, $c = 0) { $this->a = $a; $this->b = $b; $this->c = $c; } }
class Q { public $a = 1; }
class R extends P {}
function b(bool $v): string { return $v ? 'T' : 'F'; }
function c(P $x, P $y): void { echo b($x < $y), b($x <= $y), b($x > $y), b($x >= $y), ' ', $x <=> $y, ' ', $y <=> $x, "\n"; }
function d(array $x, array $y): void { echo b($x < $y), b($x <= $y), b($x > $y), b($x >= $y), ' ', $x <=> $y, ' ', $y <=> $x, "\n"; }
function m(mixed $x, mixed $y): void { echo b($x < $y), b($x <= $y), b($x > $y), b($x >= $y), ' ', $x <=> $y, ' ', $y <=> $x, "\n"; }
echo "objects\n";
c(new P(1), new P(2)); c(new P(1, 5), new P(1, 4)); c(new P(1, 1, 'b'), new P(1, 1, 'a')); c(new P(1), new P(1)); c(new P('10'), new P(9)); c(new P('a'), new P('b'));
c(new P(new P(1)), new P(new P(3))); c(new P([1, 2]), new P([1, 3])); c(new P(1), new R(1)); c(new P(NAN), new P(NAN)); $s = new P(NAN); c($s, $s);
m(new P(1), new Q); m(new Q, new stdClass); m(new stdClass, new stdClass);
echo "arrays\n";
d([1, 2], [1, 3]); d([9], [1, 1]); d([], [0]); d([], []); d([1, 2], [1, 2]); d(['a' => 1, 'b' => 2], ['b' => 2, 'a' => 1]); d(['a' => 1], ['b' => 1]); d(['a', 'b'], ['a', 'c']); d([1.5], [1]); d([[1], [2]], [[1], [3]]); d([new P(1)], [new P(2)]); d([null], [false]);
m(['x' => 1, 'y' => 'k'], ['x' => 1, 'y' => 'j']); m([3 => 'a'], ['a']);
echo "dynamic properties\n";
$x = new stdClass; $x->p = 1; $x->q = 2; $y = new stdClass; $y->q = 3; $y->p = 1; $z = new stdClass; $z->p = 1; m($x, $y); m($x, $z); $z->r = 0; m($x, $z);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"objects
TTFF -1 1
FFTT 1 -1
FFTT 1 -1
FTFT 0 0
FFTT 1 -1
TTFF -1 1
TTFF -1 1
TTFF -1 1
FFFF 1 1
FFFF 1 1
FTFT 0 0
FFFF 1 1
FFFF 1 1
FTFT 0 0
arrays
TTFF -1 1
TTFF -1 1
TTFF -1 1
FTFT 0 0
FTFT 0 0
FTFT 0 0
FFFF 1 1
TTFF -1 1
FFTT 1 -1
TTFF -1 1
TTFF -1 1
FTFT 0 0
FFTT 1 -1
FFFF 1 1
dynamic properties
TTFF -1 1
FFTT 1 -1
FFFF 1 1
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every pair of the php-src comparison matrix, with `>` and `<=`.
#[test]
fn test_container_ordering_matrix() {
    let source = r#"<?php
class test {}
$a = array(array(1,2,3), "", 1, 2.5, 0, "string", "123", "2.5", NULL, true, false, new stdclass, new stdclass, new test, array(), -PHP_INT_MAX-1, (string)(-PHP_INT_MAX-1));
foreach ([true, false] as $swap) { foreach ($a as $x) { $line = ''; foreach ($a as $y) { $r = $swap ? @($x > $y) : @($x <= $y); $line .= $r ? 'T' : 'F'; } echo $line, "\n"; } }
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"FTTTTTTTTFTFFFTTT
FFFFFFFFFFFFFFFFF
FTFFTFFFTFTFFFFTT
FTTFTFFFTFTTTTFTT
FTFFFFFFFFFFFFFTT
FTTTTFTTTFTFFFFTT
FTTTTFFTTFTFFFFTT
FTTFTFFFTFTFFFFTT
FFFFFFFFFFFFFFFFF
FTFFTFFFTFTFFFTFF
FFFFFFFFFFFFFFFFF
TTFFTTTTTFTFFFTTT
TTFFTTTTTFTFFFTTT
TTFFTTTTTFTFFFTTT
FTTTTTTTFFFFFFFTT
FTFFFFFFTFTFFFFFF
FTFFFFFFTFTFFFFFF
TFFFFFFFFTFTTTFFF
TTTTTTTTTTTTTTTTT
TFTTFTTTFTFTTTTFF
TFFTFTTTFTFFFFTFF
TFTTTTTTTTTTTTTFF
TFFFFTFFFTFTTTTFF
TFFFFTTFFTFTTTTFF
TFFTFTTTFTFTTTTFF
TTTTTTTTTTTTTTTTT
TFTTFTTTFTFTTTFTT
TTTTTTTTTTTTTTTTT
FFTTFFFFFTFTTFFFF
FFTTFFFFFTFTTFFFF
FFTTFFFFFTFFFTFFF
TFFFFFFFTTTTTTTFF
TFTTTTTTFTFTTTTTT
TFTTTTTTFTFTTTTTT
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An enum case is only ordered against itself and null.
#[test]
fn test_enum_cases_are_not_ordered() {
    let source = r#"<?php
enum Foo { case Bar; case Baz; }
$bar = Foo::Bar; $baz = Foo::Baz;
function v(mixed $x, mixed $y): void { echo json_encode([$x > $y, $x < $y, $x >= $y, $x <= $y, $x <=> $y]), "\n"; }
v($bar, $bar); v($bar, $baz); v($baz, $bar); v($bar, true); v(false, $bar); v($bar, null); v(null, $bar); v($bar, [1]); v([1], $bar); v($bar, new stdClass); v($bar, 'Bar');
v([$bar], [$bar]); v([$bar], [$baz]);
"#;
    assert_eq!(compile_and_run(source), r#"[false,false,true,true,0]
[false,false,false,false,1]
[false,false,false,false,1]
[false,false,false,false,1]
[false,false,false,false,1]
[true,false,true,false,1]
[false,true,false,true,-1]
[false,false,false,false,1]
[false,false,false,false,1]
[false,false,false,false,1]
[false,false,false,false,1]
[false,false,true,true,0]
[false,false,false,false,1]
"#);
}

/// Two distinct cyclic graphs throw instead of exhausting the stack; the same object is equal to
/// itself without a walk, and nothing leaks.
#[test]
fn test_cyclic_object_ordering_throws() {
    let source = r#"<?php
class N { public ?N $n = null; public int $i = 0; }
function m(mixed $v): mixed { return $v; }
function ring(): N { $a = new N; $b = new N; $a->n = $b; $b->n = $a; return $a; }
function go(): void {
    $a = ring(); $b = ring();
    foreach ([0, 1, 2, 3] as $k) {
        try {
            $r = match ($k) { 0 => $a <=> $b, 1 => $a < $b, 2 => m($a) <=> m($b), 3 => m($a) >= m($b) };
            echo 'no';
        } catch (Error $e) { echo $e->getMessage(), "\n"; }
    }
    echo $a <=> $a, "\n";
    $a->n->n = null; $b->n->n = null;
}
go(); go();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
0
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
Nesting level too deep - recursive dependency?
0
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `__toString()` that replaces the compared container, or throws, neither frees a borrowed
/// element nor leaks one.
#[test]
fn test_container_ordering_survives_replaced_operands() {
    let source = r#"<?php
class S { public static array $h = []; public static ?P $o = null; }
class T { function __construct(public bool $boom) {} function __toString(): string { S::$h = [str_repeat('w', 90)]; S::$o = null; if ($this->boom) throw new RuntimeException('boom'); $z = [str_repeat('q', 9), str_repeat('u', 9), 7]; return 'nn'; } }
class P { public $a; public $b; function __construct($a, $b) { $this->a = $a; $this->b = $b; } }
function m(mixed $v): mixed { return $v; }
function go(bool $boom): void {
    $s = 'z' . strrev('z');
    try { S::$h = ['a', new T($boom), 'k' . strrev('k')]; echo S::$h <=> ['a', $s, 'x'], ' '; } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
    try { S::$h = ['a', new T($boom), 'k' . strrev('k')]; echo m(S::$h) < ['a', 'nn', 'x'] ? 't' : 'f', ' '; } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
    try { S::$o = new P(new T($boom), 'k' . strrev('k')); $q = new P('nn', 'x'); echo m(S::$o) > $q ? 't' : 'f', ' '; } catch (RuntimeException $e) { echo $e->getMessage(), ' '; }
    try { S::$h = ['a', new T($boom)]; echo count(m(max(m(S::$h), m(['a', $s])))), "\n"; } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
}
go(false); go(true); go(false); S::$h = [];
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"-1 t f 2
boom boom boom boom
-1 t f 2
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `sort()` and `rsort()` order object and array elements, typed or boxed, like PHP, with enum
/// cases moved behind the values they cannot be compared with.
#[test]
fn test_sort_orders_object_and_array_elements() {
    let source = r#"<?php
class P { public function __construct(public int $v = 0) {} }
class S { public function __construct(public string $s = "") {} public function __toString(): string { return $this->s; } }
enum E { case A; case B; }
function show(array $a): void { echo json_encode($a), "\n"; }
function m(mixed $v): mixed { return $v; }
$a = [new P(3), new P(1), new P(2)];
sort($a); foreach ($a as $p) echo $p->v; echo " ";
rsort($a); foreach ($a as $p) echo $p->v; echo "\n";
$b = [[2, 1], [1, 9], [1, 2], [0]];
sort($b); show($b); rsort($b); show($b);
$h = [["b" => 2], ["b" => 1]]; sort($h); show($h);
$s = [new S("b"), new S("a")]; sort($s); echo $s[0], $s[1], "\n";
$e = [E::B, E::A, E::B]; sort($e); echo $e[0] === $e[1] || $e[1] === $e[2] ? "grouped" : "split", "\n";
$mixed = [2, E::A, "x", 1]; sort($mixed); foreach ($mixed as $x) echo $x instanceof E ? $x->name : $x, " "; echo "\n";
rsort($mixed); foreach ($mixed as $x) echo $x instanceof E ? $x->name : $x, " "; echo "\n";
$k = [3, [2], 1, [1], null]; sort($k); show($k);
$q = ["x" => [3], "y" => [1], "z" => [2]]; sort($q); show($q);
$w = ["x" => new P(2), "y" => new P(1)]; rsort($w); echo $w[0]->v, $w[1]->v, "\n";
"#;
    assert_eq!(compile_and_run(source), concat!(
        "123 321\n",
        "[[0],[1,2],[1,9],[2,1]]\n",
        "[[2,1],[1,9],[1,2],[0]]\n",
        "[{\"b\":1},{\"b\":2}]\n",
        "ab\n",
        "grouped\n",
        "1 2 x A \n",
        "A x 2 1 \n",
        "[null,1,3,[1],[2]]\n",
        "[[1],[2],[3]]\n",
        "21\n",
    ));
}

/// An object or Closure compared with a number raises PHP's notice, and a sort abandoned by a
/// throwing `__toString()` leaves the array complete and the heap clean.
#[test]
fn test_object_number_comparisons_raise_a_notice() {
    let source = r#"<?php
class C {}
class T { public function __construct(public bool $boom) {} public function __toString(): string { if ($this->boom) throw new Exception("boom"); return "t"; } }
function m(mixed $v): mixed { return $v; }
set_error_handler(function (int $level, string $message) { echo "[$level $message]"; return true; });
$o = m(new C);
var_dump($o == 1, $o == 1.5, $o < 2, 2 <= $o, $o <=> 1.5, $o > m(0.5), min($o, m(2)) === $o, max(m(2.5), $o) === 2.5);
var_dump($o == "1", $o == null, $o == true, $o == $o);
$l = [$o, m(1), m(2)]; sort($l); echo count($l), "\n";
$f = m(function () {}); var_dump($f < 2, $f == 1);
restore_error_handler();
for ($i = 0; $i < 3; $i++) {
    $a = [m(new T(true)), m("a"), m("b")];
    try { sort($a); } catch (Exception $e) { echo $e->getMessage(), " ", count($a), "\n"; }
}
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"[8 Object of class C could not be converted to int][8 Object of class C could not be converted to float][8 Object of class C could not be converted to int][8 Object of class C could not be converted to int][8 Object of class C could not be converted to float][8 Object of class C could not be converted to float][8 Object of class C could not be converted to int][8 Object of class C could not be converted to float]bool(true)
bool(false)
bool(true)
bool(false)
int(-1)
bool(true)
bool(true)
bool(true)
bool(false)
bool(false)
bool(true)
bool(true)
[8 Object of class C could not be converted to int]3
[8 Object of class Closure could not be converted to int][8 Object of class Closure could not be converted to int]bool(true)
bool(true)
boom 3
boom 3
boom 3
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A value sort of a hash that a comparison leaves by exception keeps every entry reachable,
/// and the receiver still owns a table of its own, apart from the copy it shared.
#[test]
fn test_hash_value_sorts_keep_the_array_whole_after_a_throw() {
    let source = r#"<?php
class T { public function __toString(): string { throw new RuntimeException("no"); } }
foreach (["sort", "rsort", "asort", "arsort"] as $f) {
    $a = ["p" => "b", "q" => "a", "r" => new T, "s" => "x"];
    $copy = $a;
    try { $f === "sort" ? sort($a) : ($f === "rsort" ? rsort($a) : ($f === "asort" ? asort($a) : arsort($a))); } catch (RuntimeException $e) { echo "caught "; }
    $a["z"] = "new";
    echo count($a), " ", count($copy), ":";
    foreach ($copy as $k => $v) { echo " ", $k; }
    echo "\n";
}
"#;
    assert_eq!(compile_and_run(source), "caught 5 4: p q r s\n".repeat(4));
}

/// A hash sorted by value moves enum cases behind what they cannot be compared with, like a
/// packed array does.
#[test]
fn test_hash_value_sorts_move_enum_cases_last() {
    let source = r#"<?php
enum E { case A; case B; }
$a = ["a" => E::A, "b" => 1, "c" => E::B, "d" => [2], "e" => 0];
$b = $a; $c = $a; $d = $a;
sort($a); foreach ($a as $v) { echo $v instanceof E ? $v->name : json_encode($v), " "; }
rsort($b); foreach ($b as $v) { echo $v instanceof E ? $v->name : json_encode($v), " "; }
asort($c); foreach ($c as $k => $v) { echo $k; }
arsort($d); foreach ($d as $k => $v) { echo $k; }
"#;
    assert_eq!(compile_and_run(source), "0 1 [2] A B B A [2] 1 0 ebdaccadbe");
}

/// A `__toString()` that overwrites or appends to the array being sorted frees nothing the
/// sorter still reads, and the sorted copy is not published over the new value.
#[test]
fn test_value_sorts_survive_a_comparison_that_writes_the_sorted_array() {
    for write in [r#"$a = ["new" => "n"];"#, r#"$a[] = "more";"#] {
        for array in [
            r#"["p" => new T("c"), "q" => "a", "r" => new T("b"), "s" => "d"]"#,
            r#"[new T("c"), "a", new T("b"), "d"]"#,
        ] {
            for sort in ["sort", "rsort", "asort", "arsort"] {
                if sort.starts_with('a') && !array.contains("=>") {
                    continue;
                }
                let source = format!(
                    r#"<?php
class T {{
    public function __construct(public string $s) {{}}
    public function __toString(): string {{
        global $a;
        {write}
        $junk = [];
        for ($i = 0; $i < 30; $i++) {{ $junk[] = [str_repeat("q", 40)]; }}
        return $this->s;
    }}
}}
for ($round = 0; $round < 3; $round++) {{
    $a = {array};
    {sort}($a);
}}
echo "ok";
"#
                );
                let out = compile_and_run_with_heap_debug(&source);
                assert!(out.success, "{sort} {array} {write}: {}", out.stderr);
                assert_eq!(out.stdout, "ok", "{sort} {array} {write}");
                assert!(
                    out.stderr.contains("leak summary: clean"),
                    "{sort} {array} {write}: {}",
                    out.stderr
                );
            }
        }
    }
}

/// A sort that `__toString()` leaves by exception releases every reference it took, whether
/// or not the comparison had overwritten the sorted variable first.
#[test]
fn test_value_sorts_release_their_references_after_a_throw() {
    for write in ["", r#"$a = ["new" => "n"];"#] {
        for array in [r#"["p" => "b", "q" => new T, "r" => "a"]"#, r#"["b", new T, "a"]"#] {
            for sort in ["sort", "asort"] {
                if sort == "asort" && !array.contains("=>") {
                    continue;
                }
                let source = format!(
                    r#"<?php
class T {{
    public function __toString(): string {{
        global $a;
        {write}
        throw new RuntimeException("no");
    }}
}}
for ($round = 0; $round < 3; $round++) {{
    $a = {array};
    try {{ {sort}($a); }} catch (RuntimeException $e) {{ echo "c"; }}
}}
"#
                );
                let out = compile_and_run_with_heap_debug(&source);
                assert!(out.success, "{sort} {array} {write}: {}", out.stderr);
                assert_eq!(out.stdout, "ccc", "{sort} {array} {write}");
                assert!(
                    out.stderr.contains("leak summary: clean"),
                    "{sort} {array} {write}: {}",
                    out.stderr
                );
            }
        }
    }
}

/// An array copied while it is being sorted shares the table being sorted: the copy keeps
/// every value and sees the sorted, renumbered result, as in PHP.
#[test]
fn test_sort_keeps_a_copy_taken_during_a_comparison() {
    let source = r#"<?php
class T {
    public function __construct(public string $s) {}
    public function __toString(): string {
        global $a, $saved;
        if (count($saved) === 0) { $saved = $a; $a = ["new" => "n"]; }
        return $this->s;
    }
}
function show(array $x): void { foreach ($x as $k => $v) { echo $k, "=", $v instanceof T ? "T" . $v->s : $v, " "; } echo "\n"; }
$saved = [];
$a = ["p" => new T("c"), "q" => "a", "r" => new T("b")];
sort($a); show($a); show($saved);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "new=n \n0=a 1=Tb 2=Tc \n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// `array_multisort()` keeps both arrays alive while a `__toString()` empties or replaces the
/// variables it was called on.
#[test]
fn test_multisort_survives_a_comparison_that_writes_the_sorted_arrays() {
    let source = r#"<?php
class T {
    public function __construct(public string $s) {}
    public function __toString(): string {
        global $a, $b;
        $a = [];
        $b = [];
        $junk = [];
        for ($i = 0; $i < 30; $i++) { $junk[] = [str_repeat("q", 40)]; }
        return $this->s;
    }
}
function run(array &$x, array &$y): void { array_multisort($x, $y); }
for ($round = 0; $round < 3; $round++) {
    $a = [new T("c"), "a", new T("b")];
    $b = [1, "x", 2];
    run($a, $b);
}
echo count($a), count($b);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "00");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A comparison whose result is discarded still raises its notice, so an error handler runs.
#[test]
fn test_discarded_object_number_comparisons_still_raise_the_notice() {
    let source = r#"<?php
function m(mixed $v): mixed { return $v; }
function f(mixed $x): void { $x < 2; $x <=> 2; 1.5 > $x; echo "a"; }
set_error_handler(function (int $level, string $message) { echo "H"; return true; });
f(m(new stdClass()));
$y = $argc > 5 ? 1 : new stdClass();
$y < 2;
echo "b";
"#;
    assert_eq!(compile_and_run(source), "HHHaHb");
}

/// A global written by `__toString()` or an error handler during a comparison is read back,
/// not replaced by the constant assigned before it.
#[test]
fn test_comparison_callbacks_invalidate_propagated_globals() {
    let source = r#"<?php
class C { public function __toString(): string { $GLOBALS['g'] = 1; return "x"; } }
function m(mixed $v): mixed { return $v; }
$o = new C;
$g = 0; $o == 'x'; echo $g;
$g = 0; $r = $o < 'y'; echo $g;
$g = 0; if ($o == "x") { echo $g; }
set_error_handler(function (int $level, string $message) { $GLOBALS['g'] = 9; return true; });
$n = m(new stdClass());
$g = 0; $n < 2; echo $g;
$g = 0; $n == 2; echo $g;
"#;
    assert_eq!(compile_and_run(source), "11199");
}

/// A number beside an object or Closure inside an array or an object is read again after the
/// conversion notice reached the error handler, and an enum case there raises no notice.
#[test]
fn test_nested_object_number_comparisons_read_the_number_after_the_notice() {
    let out = compile_and_run(
        r#"<?php
class P { public $v; }
enum E { case A; }
function run(): void {
    $n = strlen("ab");
    $next = strlen("");
    set_error_handler(function ($no, $message) use (&$n, &$next) { $n = $next; return true; });
    $o = new stdClass;
    $f = function () { return 1; };
    $r = [&$n];
    $n = 2; echo [$o] <=> $r, " ", $n, ";";
    $n = 2; echo $r <=> [$o], ";";
    $n = 2; echo [$f] <=> $r, ";";
    $n = 2.5; $next = 1.0; echo [$o] == $r ? "eq" : "ne", ";";
    $next = 0;
    $p = new P;
    $q = new P;
    $p->v = $o;
    $q->v = &$n;
    $n = 2; echo $p <=> $q, ";";
    $n = 2; echo $q <=> $p, ";";
    echo [E::A] <=> [1], " ", [E::A] == [1] ? "eq" : "ne";
}
run();
"#,
    );
    assert_eq!(out, "1 0;-1;1;eq;1;-1;1 ne");
}
