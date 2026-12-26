//! Purpose:
//! Regression tests for `usort()`, `uasort()` and `uksort()` whose comparator throws or answers
//! with a boolean: the array they leave must be the one PHP leaves.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data` through the arrays test module.
//!
//! Key details:
//! - Expected output is what PHP 8.3 prints for the same script.
//! - `$argc` keeps the sizes and throw points unknown at compile time.

use crate::support::*;

/// A comparator that throws at several points, below and above the insertion-sort size, leaves
/// the partly sorted array PHP leaves and is not called again.
#[test]
fn test_user_sorts_leave_phps_array_when_the_comparator_throws() {
    let out = compile_and_run(
        r#"<?php
function mk(int $n, string $kind): array {
    $a = []; $seed = 7;
    for ($i = 0; $i < $n; $i++) {
        $seed = ($seed * 1103515245 + 12345) % 2147483648;
        $v = intdiv($seed, 65536) % 50;
        $a[] = $kind === "s" ? "v$v" : $v;
    }
    return $a;
}
function hsh(array $a): array { $h = []; foreach ($a as $i => $v) { $h["k" . (($i * 7) % count($a))] = $v; } return $h; }
function show(array $a): string { $o = []; foreach ($a as $k => $v) { $o[] = "$k=$v"; } return implode(",", $o); }
function one(int $n, int $at): void {
    foreach (["ints", "strings", "values", "keys"] as $f) {
        $c = 0;
        $cmp = function ($x, $y) use (&$c, $at) { if (++$c == $at) throw new Exception("t"); return $x <=> $y; };
        $a = $f === "strings" ? mk($n, "s") : ($f === "ints" ? mk($n, "i") : hsh(mk($n, "i")));
        try {
            if ($f === "ints" || $f === "strings") usort($a, $cmp);
            elseif ($f === "values") uasort($a, $cmp);
            else uksort($a, $cmp);
            echo "$f ok $c ", show($a), "\n";
        } catch (Exception $e) { echo "$f threw $c ", show($a), "\n"; }
    }
}
foreach ([5, 20] as $n) foreach ([1, 2, 7, 25, 1000] as $at) one($n * $argc, $at);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "ints threw 1 0=14,1=6,2=18,3=24,4=31\n",
            "strings threw 1 0=v14,1=v6,2=v18,3=v24,4=v31\n",
            "values threw 1 k0=14,k2=6,k4=18,k1=24,k3=31\n",
            "keys threw 1 k0=14,k2=6,k4=18,k1=24,k3=31\n",
            "ints threw 2 0=6,1=14,2=18,3=24,4=31\n",
            "strings threw 2 0=v14,1=v6,2=v18,3=v24,4=v31\n",
            "values threw 2 k2=6,k0=14,k4=18,k1=24,k3=31\n",
            "keys threw 2 k0=14,k2=6,k4=18,k1=24,k3=31\n",
            "ints ok 5 0=6,1=14,2=18,3=24,4=31\n",
            "strings threw 7 0=v14,1=v18,2=v24,3=v31,4=v6\n",
            "values ok 5 k2=6,k0=14,k4=18,k1=24,k3=31\n",
            "keys threw 7 k0=14,k1=24,k2=6,k3=31,k4=18\n",
            "ints ok 5 0=6,1=14,2=18,3=24,4=31\n",
            "strings ok 7 0=v14,1=v18,2=v24,3=v31,4=v6\n",
            "values ok 5 k2=6,k0=14,k4=18,k1=24,k3=31\n",
            "keys ok 7 k0=14,k1=24,k2=6,k3=31,k4=18\n",
            "ints ok 5 0=6,1=14,2=18,3=24,4=31\n",
            "strings ok 7 0=v14,1=v18,2=v24,3=v31,4=v6\n",
            "values ok 5 k2=6,k0=14,k4=18,k1=24,k3=31\n",
            "keys ok 7 k0=14,k1=24,k2=6,k3=31,k4=18\n",
            "ints threw 1 0=14,1=6,2=18,3=24,4=31,5=15,6=34,7=40,8=35,9=13,10=13,11=13,12=30,13=24,14=49,15=22,16=35,17=4,18=0,19=10\n",
            "strings threw 1 0=v14,1=v6,2=v18,3=v24,4=v31,5=v15,6=v34,7=v40,8=v35,9=v13,10=v13,11=v13,12=v30,13=v24,14=v49,15=v22,16=v35,17=v4,18=v0,19=v10\n",
            "values threw 1 k0=14,k7=6,k14=18,k1=24,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k10=13,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35,k19=4,k6=0,k13=10\n",
            "keys threw 1 k0=14,k7=6,k14=18,k1=24,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k10=13,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35,k19=4,k6=0,k13=10\n",
            "ints threw 2 0=13,1=14,2=6,3=18,4=24,5=31,6=15,7=34,8=40,9=35,10=13,11=13,12=30,13=24,14=49,15=22,16=35,17=4,18=0,19=10\n",
            "strings threw 2 0=v13,1=v14,2=v6,3=v18,4=v24,5=v31,6=v15,7=v34,8=v40,9=v35,10=v13,11=v13,12=v30,13=v24,14=v49,15=v22,16=v35,17=v4,18=v0,19=v10\n",
            "values threw 2 k10=13,k0=14,k7=6,k14=18,k1=24,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35,k19=4,k6=0,k13=10\n",
            "keys threw 2 k0=14,k7=6,k14=18,k1=24,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k10=13,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35,k19=4,k6=0,k13=10\n",
            "ints threw 7 0=6,1=31,2=15,3=34,4=40,5=35,6=13,7=4,8=0,9=10,10=13,11=14,12=18,13=24,14=13,15=30,16=24,17=49,18=22,19=35\n",
            "strings threw 7 0=v6,1=v31,2=v15,3=v34,4=v40,5=v35,6=v13,7=v0,8=v10,9=v13,10=v14,11=v18,12=v24,13=v13,14=v30,15=v24,16=v49,17=v22,18=v35,19=v4\n",
            "values threw 7 k7=6,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k19=4,k6=0,k13=10,k10=13,k0=14,k14=18,k1=24,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35\n",
            "keys threw 7 k0=14,k7=6,k1=24,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k10=13,k14=18,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35,k19=4,k6=0,k13=10\n",
            "ints threw 25 0=6,1=4,2=0,3=10,4=13,5=13,6=14,7=18,8=24,9=31,10=15,11=34,12=40,13=35,14=13,15=30,16=24,17=49,18=22,19=35\n",
            "strings threw 25 0=v0,1=v10,2=v13,3=v13,4=v14,5=v6,6=v18,7=v24,8=v15,9=v31,10=v34,11=v40,12=v35,13=v13,14=v30,15=v24,16=v49,17=v22,18=v35,19=v4\n",
            "values threw 25 k7=6,k19=4,k6=0,k13=10,k3=13,k10=13,k0=14,k14=18,k1=24,k8=31,k15=15,k2=34,k9=40,k16=35,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35\n",
            "keys threw 25 k0=14,k1=24,k10=13,k7=6,k13=10,k14=18,k8=31,k15=15,k2=34,k9=40,k16=35,k3=13,k17=13,k4=30,k11=24,k18=49,k5=22,k12=35,k19=4,k6=0\n",
            "ints ok 83 0=0,1=4,2=6,3=10,4=13,5=13,6=13,7=14,8=15,9=18,10=22,11=24,12=24,13=30,14=31,15=34,16=35,17=35,18=40,19=49\n",
            "strings ok 82 0=v0,1=v10,2=v13,3=v13,4=v13,5=v14,6=v15,7=v18,8=v22,9=v24,10=v24,11=v30,12=v31,13=v34,14=v35,15=v35,16=v4,17=v40,18=v49,19=v6\n",
            "values ok 83 k6=0,k19=4,k7=6,k13=10,k3=13,k10=13,k17=13,k0=14,k15=15,k14=18,k5=22,k1=24,k11=24,k4=30,k8=31,k2=34,k16=35,k12=35,k9=40,k18=49\n",
            "keys ok 86 k0=14,k1=24,k10=13,k11=24,k12=35,k13=10,k14=18,k15=15,k16=35,k17=13,k18=49,k19=4,k2=34,k3=13,k4=30,k5=22,k6=0,k7=6,k8=31,k9=40\n",
        )
    );
}

/// The partly sorted array reaches a property, a static property, an array element and the
/// calls made by name, through `call_user_func_array()` and through a first-class callable.
#[test]
fn test_thrown_usort_is_stored_in_every_kind_of_receiver() {
    let out = compile_and_run(
        r#"<?php
class Holder { public array $items = [5, 3, 9, 1, 7, 2]; public static array $shared = [5, 3, 9, 1, 7, 2]; }
function thrower(int $at) { $c = 0; return function (mixed $x, mixed $y) use (&$c, $at) { if (++$c == $at) throw new Exception("t"); return $x <=> $y; }; }
function show(array $a): string { return implode(",", $a); }
function property(int $at) { $o = new Holder; try { usort($o->items, thrower($at)); } catch (Exception $e) { echo "property ", show($o->items), "\n"; } }
function shared(int $at) { Holder::$shared = [5, 3, 9, 1, 7, 2]; try { usort(Holder::$shared, thrower($at)); } catch (Exception $e) { echo "static ", show(Holder::$shared), "\n"; } }
function element(int $at) { $n = ["x" => [5, 3, 9, 1, 7, 2]]; try { usort($n["x"], thrower($at)); } catch (Exception $e) { echo "element ", show($n["x"]), "\n"; } }
function by_name(int $at) { $a = [5, 3, 9, 1, 7, 2]; $f = "usort"; try { $f($a, thrower($at)); } catch (Exception $e) { echo "by-name ", show($a), "\n"; } }
function cufa(int $at) { $a = [5, 3, 9, 1, 7, 2]; try { call_user_func_array("usort", [&$a, thrower($at)]); } catch (Exception $e) { echo "call_user_func_array ", show($a), "\n"; } }
function first_class(int $at) { $a = [5, 3, 9, 1, 7, 2]; $g = usort(...); try { $g($a, thrower($at)); } catch (Exception $e) { echo "first-class ", show($a), "\n"; } }
for ($i = 2; $i <= 6; $i += 2) {
    $at = $i * $argc;
    property($at); shared($at); element($at); by_name($at); cufa($at); first_class($at);
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "property 3,5,9,1,7,2\n",
            "static 3,5,9,1,7,2\n",
            "element 3,5,9,1,7,2\n",
            "by-name 3,5,9,1,7,2\n",
            "call_user_func_array 3,5,9,1,7,2\n",
            "first-class 3,5,9,1,7,2\n",
            "property 3,5,1,9,7,2\n",
            "static 3,5,1,9,7,2\n",
            "element 3,5,1,9,7,2\n",
            "by-name 3,5,1,9,7,2\n",
            "call_user_func_array 3,5,1,9,7,2\n",
            "first-class 3,5,1,9,7,2\n",
            "property 1,3,5,9,7,2\n",
            "static 1,3,5,9,7,2\n",
            "element 1,3,5,9,7,2\n",
            "by-name 1,3,5,9,7,2\n",
            "call_user_func_array 1,3,5,9,7,2\n",
            "first-class 1,3,5,9,7,2\n",
        )
    );
}

/// A comparator answering `false` is asked again with its operands swapped, with PHP's call
/// count, result and one deprecation for each sort.
#[test]
fn test_boolean_comparator_is_asked_again_with_swapped_operands() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $type, string $message): bool { echo "[", $message, "]\n"; return true; });
function show(array $a): string { $o = []; foreach ($a as $k => $v) { $o[] = "$k=$v"; } return implode(",", $o); }
$base = [5 * $argc, 3, 9, 1, 7, 2, 8, 6, 4, 0, 15, 13, 19, 11, 17, 12, 18, 16, 14, 10];
$calls = 0;
$a = $base; usort($a, function ($x, $y) use (&$calls) { $calls++; return $x > $y; }); echo show($a), " ", $calls, "\n";
$calls = 0;
$a = $base; uasort($a, function ($x, $y) use (&$calls) { $calls++; return $x < $y; }); echo show($a), " ", $calls, "\n";
$calls = 0;
$a = $base; uksort($a, function ($x, $y) use (&$calls) { $calls++; return $x > $y; }); echo show($a), " ", $calls, "\n";
$variable = [function (mixed $x, mixed $y): mixed { return $x > $y; }];
$a = $base; usort($a, $variable[0]); echo show($a), "\n";
for ($at = 2; $at <= 8; $at += 3) {
    $calls = 0;
    $a = [5 * $argc, 3, 9, 1, 7, 2];
    try { usort($a, function ($x, $y) use (&$calls, $at) { if (++$calls == $at) { throw new Exception("t"); } return $x > $y; }); }
    catch (Exception $e) { echo "threw ", show($a), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "[usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "0=0,1=1,2=2,3=3,4=4,5=5,6=6,7=7,8=8,9=9,10=10,11=11,12=12,13=13,14=14,15=15,16=16,17=17,18=18,19=19 92\n",
            "[uasort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "12=19,16=18,14=17,17=16,10=15,18=14,11=13,15=12,13=11,19=10,2=9,6=8,4=7,7=6,0=5,8=4,1=3,5=2,3=1,9=0 99\n",
            "[uksort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "0=5,1=3,2=9,3=1,4=7,5=2,6=8,7=6,8=4,9=0,10=15,11=13,12=19,13=11,14=17,15=12,16=18,17=16,18=14,19=10 56\n",
            "[usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "0=0,1=1,2=2,3=3,4=4,5=5,6=6,7=7,8=8,9=9,10=10,11=11,12=12,13=13,14=14,15=15,16=16,17=17,18=18,19=19\n",
            "[usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "threw 0=3,1=5,2=9,3=1,4=7,5=2\n",
            "[usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "threw 0=3,1=5,2=1,3=9,4=7,5=2\n",
            "[usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]\n",
            "threw 0=1,1=3,2=5,3=7,4=9,5=2\n",
        )
    );
}

/// A boolean sort run inside an integer comparator leaves no `false` marker behind for the
/// enclosing sort, indexed or keyed.
#[test]
fn test_nested_boolean_sort_does_not_change_the_outer_answers() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $type, string $message): bool { return true; });
$n = (int) ($argc + 1);
function inner(): void { $t = [1, 1]; usort($t, fn($x, $y) => $x > $y); }
$a = [$n, 1]; usort($a, function ($x, $y) { inner(); return $x <=> $y; }); echo implode(",", $a), "\n";
$h = ["b" => $n, "a" => 1]; uasort($h, function ($x, $y) { inner(); return $x <=> $y; }); echo implode(",", $h), "\n";
$k = [2 => 1, 1 => $n]; uksort($k, function ($x, $y) { inner(); return $x <=> $y; }); echo implode(",", $k), "\n";
"#,
    );
    assert_eq!(out, "1,2\n1,2\n2,1\n");
}

/// After a `false` answer, the sign of the swapped answer is reversed, so a comparator that only
/// ever answers `-1` or `false` still sorts.
#[test]
fn test_swapped_answer_keeps_its_sign_when_negative() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $type, string $message): bool { return true; });
$n = (int) ($argc + 1);
$a = [$n, 1, 3]; usort($a, fn($x, $y) => $x < $y ? -1 : false); echo implode(",", $a), "\n";
$h = ["b" => $n, "a" => 1, "c" => 3]; uasort($h, fn($x, $y) => $x < $y ? -1 : false); echo implode(",", $h), "\n";
$k = [$n => 1, 1 => 2, 3 => 3]; uksort($k, fn($x, $y) => $x < $y ? -1 : false); echo implode(",", $k), "\n";
$s = ["b", "a", "c"]; usort($s, fn($x, $y) => $x < $y ? -5 : false); echo implode(",", $s), "\n";
"#,
    );
    assert_eq!(out, "1,2,3\n1,2,3\n2,1,3\na,b,c\n");
}

/// A sort run inside a boolean comparator resets PHP's "deprecation already reported" memory, so
/// the outer sort reports again, but only for the first call of a comparison, never the swapped one.
#[test]
fn test_nested_sort_deprecation_count_matches_php() {
    let out = compile_and_run(
        r#"<?php
class Seen { public static int $count = 0; }
set_error_handler(function (int $type, string $message): bool { Seen::$count++; return true; });
function inner(): void { $t = []; usort($t, fn($x, $y) => $x <=> $y); }
$n = (int) ($argc + 4);
$a = [$n, 3, 9, 1, 7, 2]; usort($a, function ($x, $y) { inner(); return $x > $y; });
echo implode(",", $a), " ", Seen::$count, "\n";
Seen::$count = 0;
$h = [$n, 3, 9, 1, 7, 2]; uasort($h, function ($x, $y) { inner(); return $x > $y; });
echo implode(",", $h), " ", Seen::$count, "\n";
"#,
    );
    assert_eq!(out, "1,2,3,5,7,9 12\n1,2,3,5,7,9 12\n");
}

/// `eval()` shares PHP's rule: a sort run inside a boolean comparator makes the outer sort report
/// its deprecation again on the next comparison.
#[test]
fn test_eval_nested_sort_deprecation_count_matches_php() {
    let out = compile_and_run(
        r#"<?php
$code = 'function h($type, $message) { echo "D"; return true; } set_error_handler("h");
function inner() { $t = []; usort($t, function ($x, $y) { return $x <=> $y; }); }
$a = [5, 3, 9, 1, 7, 2]; usort($a, function ($x, $y) { inner(); return $x > $y; });
echo " ", implode(",", $a);';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "DDDDDDDDDDDD 1,2,3,5,7,9");
}
