//! Purpose:
//! Order of evaluation and lifetime of `$place = &$array[...]`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5; each program must end without a leak.

use crate::support::*;

/// A target that throws leaves nothing holding the source's element.
#[test]
fn test_failed_reference_assignment_holds_no_alias() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n} "; } }
class P { public $q = null; }
function fail() { throw new Exception('x'); }
function failp(): P { throw new Exception('x'); }
function f() { $a = [new D('a')]; $dest = []; try { $dest[fail()] =& $a[0]; } catch (Exception $e) { echo 'caught '; } unset($a); echo "after\n"; }
function g() { $a = [new D('b')]; try { failp()->q =& $a[0]; } catch (Exception $e) { echo 'caught '; } unset($a); echo "after\n"; }
function k() { $a = [new D('d')]; $dest = []; $dest[1] =& $a[0]; unset($a); echo "held "; unset($dest); echo "after\n"; }
f(); g(); k();
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"caught ~a after
caught ~b after
held ~d after
"##);
}

/// The target's calls run before the source's, and loops keep one alias per iteration.
#[test]
fn test_reference_assignment_evaluates_its_target_first() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class P { public $q = null; }
function i($x) { echo "i$x,"; return $x; }
function p($p) { echo "p,"; return $p; }
function f() { $a = [1, 2]; $d = []; $d[i(3)] =& $a[i(1)]; $a[1] = 9; echo json_encode($d), "\n"; }
function g() { $a = [1, 2]; $o = new P; p($o)->q =& $a[i(1)]; $a[1] = 9; echo json_encode($o), "\n"; }
f(); g();
class T { public $q; public $r; function me($x): T { echo "me$x,"; return $this; } }
function j() { $a = [1, 2]; $t = new T; $t->me(1)->q =& $a[i(1)]; $a[1] = 9; echo json_encode($t), "\n"; }
function m() { $a = [1, 2]; $d = ['x' => 5]; $k = 'x'; foreach ([0, 1] as $n) { $d[$k . $n] =& $a[$n]; } $a[0] = 7; $a[1] = 8; echo json_encode($d), "\n"; }
function o($bad) { $a = [1]; $d = []; try { $d[$bad] =& $a[0]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
function q() { $a = ['s']; $d = []; for ($n = 0; $n < 3; $n++) { if ($n == 1) continue; $d[strtoupper("k$n")] =& $a[0]; $a[0] .= $n; } return $d; }
j(); m(); echo json_encode(q()), "\n";
$ga = [1, 2]; $gd = []; $gd[i(1)] =& $ga[i(0)]; $ga[0] = 4; echo json_encode($gd), "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"i3,i1,{"3":9}
p,i1,{"q":9}
me1,i1,{"q":9,"r":null}
{"x":5,"x0":7,"x1":8}
{"K0":"s02","K2":"s02"}
i1,i0,{"1":4}
"##);
}

/// Magic constants in the index of a referenced element are replaced like anywhere else.
#[test]
fn test_magic_constants_in_a_referenced_index() {
    let out = compile_and_run_with_heap_debug(r##"<?php
namespace N;
class G {
    const K = 'k';
    function m() {
        $d = ['k' => 1, 'm' => 2];
        $a = &$d[self::K]; $a = 5;
        $r = [&$d[__FUNCTION__], 'z' => &$d['m']]; $r[0] = 7;
        $q =& $d[__FUNCTION__];
        echo json_encode($d), $q, "\n";
    }
}
(new G)->m();
$a = [__LINE__ => 1, __NAMESPACE__ => 2];
$r =& $a[__LINE__ - 1]; $r = 9;
$s = [&$a[__NAMESPACE__]]; $s[0] = 8;
echo json_encode($a), "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"{"k":5,"m":7}7
{"14":9,"N":8}
"##);
}

/// A `yield`, a closure or a builtin that needs a library works inside a referenced index.
#[test]
fn test_calls_and_yield_in_a_referenced_index() {
    let out = compile_and_run_with_heap_debug(r##"<?php
function direct() { $a = [1, 2]; $r =& $a[(int) yield 'first']; $r = 9; yield $a; }
function literal() { $a = [1, 2]; $x = [&$a[(int) yield 'second']]; $x[0] = 4; yield $a; }
foreach ([direct(), literal()] as $g) { echo $g->current(), json_encode($g->send(1)), "\n"; }
$b = ['e' => 1]; $z =& $b[(function () { return 'e'; })()]; $z = 3; echo json_encode($b), "\n";
$h = [md5('a') => 1]; $y =& $h[\hash('md5', 'a')]; $y = 4; echo json_encode($h), "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"first[1,9]
second[1,4]
{"e":3}
{"0cc175b9c0f1b6a831c399e269772661":4}
"##);
}
