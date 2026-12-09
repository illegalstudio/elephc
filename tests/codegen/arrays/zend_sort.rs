//! Purpose:
//! Regression tests for the user-callback sorts (`usort()`, `uasort()`, `uksort()`), which run
//! php's own `zend_sort` (insertion sort up to 16 elements, hybrid quicksort above) from one
//! AST-built prelude (`array_gradual_prelude`), so the comparator call sequence is php's.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expectation is verbatim `php -n` (8.5) output for the same program.
//! - The echoing comparators cover the insertion path (n <= 16 inside the helpers), the
//!   quicksort path (n = 20, 40) and the call count at n = 1000.
//! - A comparator returning a bool raises php's one deprecation per sort and is retried with
//!   swapped operands; the handler prints it so the expectation carries no file path.

use crate::support::*;

/// The comparator call sequence of php's zend_sort over 20 and 40 elements.
#[test]
fn test_usort_call_sequence_matches_php_for_n_20_and_40() {
    let out = compile_and_run(
        r#"<?php
function data(int $n, int $seed): array {
    $a = [];
    $x = $seed;
    for ($i = 0; $i < $n; $i++) { $x = ($x * 1103515245 + 12345) % 2147483648; $a[] = $x % 50; }
    return $a;
}
foreach ([20, 40] as $n) {
    $a = data($n, 5);
    usort($a, function ($p, $q) { echo "[$p,$q]"; return $p <=> $q; });
    echo "\n", implode(",", $a), "\n";
}
"#,
    );
    assert_eq!(
        out,
        r#"[24,18][27,18][24,27][24,20][24,7][24,36][4,24][24,29][11,24][24,26][38,24][41,24][10,24][24,3][24,8][24,43][27,24][42,24][25,24][47,24][18,8][18,20][20,7][18,7][8,7][20,4][18,4][8,4][7,4][20,11][18,11][8,11][20,10][11,10][7,10][8,10][20,3][11,3][8,3][4,3][43,47][47,25][43,25][47,42][43,42][25,42][47,27][43,27][42,27][25,27][47,26][43,26][42,26][27,26][25,26][47,41][42,41][26,41][27,41][47,38][42,38][27,38][41,38][47,29][42,29][38,29][26,29][27,29][47,36][42,36][38,36][27,36][29,36][47,27][42,27][38,27][29,27][26,27][27,27]
3,4,7,8,10,11,18,20,24,25,26,27,27,29,36,38,41,42,43,47
[24,48][48,3][24,3][24,20][24,7][24,36][42,24][39,24][2,24][24,29][1,24][24,26][22,24][24,3][24,8][24,43][39,24][6,24][24,18][24,25][7,24][24,42][18,24][24,27][15,24][24,10][24,41][0,24][24,38][29,24][42,24][41,24][22,24][24,11][24,4][24,27][35,24][10,24][24,47][25,24][3,6][6,4][3,4][4,20][11,4][22,4][0,4][4,7][10,4][15,4][18,4][7,4][18,4][10,4][8,4][3,4][4,2][4,1][4,22][3,1][0,1][3,3][1,3][3,2][3,2][1,2][22,7][22,8][7,8][22,10][8,10][22,18][10,18][22,7][18,7][10,7][8,7][7,7][22,18][10,18][18,18][22,15][18,15][8,15][10,15][22,10][18,10][10,10][7,10][8,10][22,20][18,20][18,20][22,22][18,22][20,22][22,11][20,11][18,11][10,11][15,11][22,6][20,6][18,6][11,6][10,6][7,6][6,7][47,42][48,42][47,48][47,27][47,35][47,38][47,41][47,42][47,29][47,41][47,27][47,25][47,25][47,43][47,39][47,26][47,29][47,36][47,39][47,42][42,27][39,27][42,39][39,27][39,35][39,38][39,41][36,39][39,42][29,39][39,29][39,41][26,39][39,42][39,39][39,25][39,25][39,43][43,42][43,41][42,41][43,42][42,42][41,42][43,41][42,41][42,41][41,41][43,42][42,42][42,42][41,42][27,25][27,27][27,35][35,38][38,36][35,36][38,29][35,29][27,29][27,29][38,29][35,29][27,29][29,29][38,26][35,26][29,26][27,26][26,25][38,39][39,25][36,25][29,25][27,25][26,25][25,25]
0,1,2,3,3,4,6,7,7,8,10,10,11,15,18,18,20,22,22,24,25,25,26,27,27,29,29,35,36,38,39,39,41,41,42,42,42,43,47,48
"#
    );
}

/// Call count at n = 1000, stability for equal keys, key-preserving sorts, a bool comparator
/// (one deprecation, swapped retry) and ints compared through a literal builtin name.
#[test]
fn test_user_sorts_match_php_stability_bool_and_builtin_comparators() {
    let out = compile_and_run(
        r#"<?php
function data(int $n, int $seed): array {
    $a = [];
    $x = $seed;
    for ($i = 0; $i < $n; $i++) { $x = ($x * 1103515245 + 12345) % 2147483648; $a[] = $x % 50; }
    return $a;
}
// call count for n = 1000 (php's count, observable through the comparator)
$calls = 0;
$big = data(1000, 7);
usort($big, function ($p, $q) use (&$calls) { $calls++; return $p <=> $q; });
echo $calls, " ", $big[0], " ", $big[999], "\n";
// stability with equal keys, value and key sorts
$eq = [];
for ($i = 0; $i < 60; $i++) { $eq[] = ["k" => $i % 4, "i" => $i]; }
usort($eq, function ($p, $q) { return $p["k"] <=> $q["k"]; });
echo implode(",", array_map(fn($e) => $e["i"], $eq)), "\n";
$h = ["x" => 3, "y" => 1, "z" => 3, "w" => 1, "v" => 2, "u" => 1, "t" => 3];
uasort($h, function ($p, $q) { echo "[$p,$q]"; return $p <=> $q; });
echo "\n", json_encode($h), "\n";
uksort($h, function ($p, $q) { echo "[$p,$q]"; return strcmp($p, $q); });
echo "\n", json_encode($h), "\n";
set_error_handler(function ($no, $str) { echo "ERR[$no] $str\n"; return true; });
$b = data(25, 3);
usort($b, function ($p, $q) { return $p > $q; });
echo implode(",", $b), "\n";
$c = data(9, 4);
usort($c, function ($p, $q) { echo "[$p,$q]"; return $p < $q; });
echo "\n", implode(",", $c), "\n";
// ints compared through a builtin named by a literal: php coerces them to strings
$n = [10, 9, 100, 1];
usort($n, 'strcmp');
echo implode(",", $n), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"10134 0 49
0,4,8,12,16,20,24,28,32,36,40,44,48,52,56,1,5,9,13,17,21,25,29,33,37,41,45,49,53,57,2,6,10,14,18,22,26,30,34,38,42,46,50,54,58,3,7,11,15,19,23,27,31,35,39,43,47,51,55,59
[3,1][3,3][3,1][3,1][1,1][3,2][3,2][1,2][3,1][3,1][2,1][1,1][3,3]
{"y":1,"w":1,"u":1,"v":2,"x":3,"z":3,"t":3}
[y,w][y,u][w,u][y,v][w,v][u,v][y,x][w,x][y,z][z,t][x,t][v,t][t,u]
{"t":3,"u":1,"v":2,"w":1,"x":3,"y":1,"z":3}
ERR[8192] usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero
2,3,4,4,7,11,15,16,19,19,19,22,23,24,28,29,30,32,36,36,38,39,39,40,45
[29,28]ERR[8192] usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero
[28,29][28,11][11,28][11,2][2,11][2,33][11,33][28,33][29,33][2,10][11,10][10,11][2,33][11,33][29,33][33,33][33,33][2,12][11,12][29,12][12,29][28,12][12,28][2,15][11,15][28,15][15,28][12,15]
33,33,29,28,15,12,11,10,2
1,10,100,9
"#
    );
}

/// `sort()`/`rsort()` over ints and strings run the same zend_sort engine as the callback sorts,
/// so elements that compare equal (`"10"`, `"1e1"`, `"010"`, `"10.0"`) land where php puts them,
/// and strings order by php's numeric-string rule rather than by bytes.
#[test]
fn test_builtin_sorts_order_equal_elements_like_php() {
    let out = compile_and_run(
        r##"<?php
$loose = ["10", "1e1", "9", "010", "10.0", "1e1", "abc", "2", "0x1", "1e1 ", " 10", "10"];
$c = $loose; sort($c); echo json_encode($c), "\n";
$c = $loose; rsort($c); echo json_encode($c), "\n";
$vals = ["5", "5.0", "5e0", "05", "7", "7.0", "7e0", "007", "3", "3.0", "3e0", "03"];
$x = 11; $big = [];
for ($i = 0; $i < 60; $i++) { $x = ($x * 1103515245 + 12345) % 2147483648; $big[] = $vals[$x % 12]; }
$c = $big; sort($c); echo implode(",", $c), "\n";
$c = $big; rsort($c); echo implode(",", $c), "\n";
$x = 3; $ints = [];
for ($i = 0; $i < 3000; $i++) { $x = ($x * 1103515245 + 12345) % 2147483648; $ints[] = ($x % 200) - 100; }
$c = $ints; sort($c); echo md5(implode(",", $c)), "\n";
$c = $ints; rsort($c); echo md5(implode(",", $c)), "\n";
$s = [];
foreach ($ints as $v) { $s[] = "k" . $v; }
sort($s); echo md5(implode(",", $s)), "\n";
rsort($s); echo md5(implode(",", $s)), "\n";
$t = [5]; sort($t); echo json_encode($t), "\n";
$t = []; sort($t); echo json_encode($t), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"["0x1","2","9","10","1e1","010","10.0","1e1","1e1 "," 10","10","abc"]
["abc","10","1e1","010","10.0","1e1","1e1 ","9","2","0x1"," 10","10"]
3,3.0,3.0,3e0,3,3,3e0,3e0,3,03,3.0,3e0,3,3,3,3,3.0,03,3.0,05,5,5.0,5e0,05,5.0,5e0,05,5,05,5.0,5,5,5.0,05,5.0,5.0,5e0,5.0,5.0,5e0,05,5,7e0,007,007,7,7.0,7.0,7e0,007,7e0,7e0,007,007,7,7e0,007,7e0,7e0,007
7e0,007,007,7,7.0,7.0,7e0,007,7e0,7e0,007,007,7,7e0,007,7e0,7e0,007,05,5,5.0,5e0,05,5.0,5e0,05,5,05,5.0,5,5,5.0,05,5.0,5.0,5e0,5.0,5.0,5e0,05,5,3,3.0,3.0,3e0,3,3,3e0,3e0,3,03,3.0,3e0,3,3,3,3,3.0,03,3.0
afc831783830e79ff6e106d7ce43aeab
2bca023a59cd0990e11f52467293883b
db505824066bd66ee32974b243b9661f
8b18c044988e68795a0d31e6735bbf51
[5]
[]
"##
    );
}

/// `sort()` over ints and strings stays near n log n: growing the input 8x costs about 10x, where
/// the insertion sorts this replaced cost about 64x. The bound (30x) leaves room for a loaded host.
#[test]
fn test_builtin_sorts_scale_near_n_log_n() {
    let out = compile_and_run(
        r#"<?php
function make(int $n, bool $strings): array {
    $a = [];
    $x = 12345;
    for ($i = 0; $i < $n; $i++) {
        $x = ($x * 1103515245 + 12345) % 2147483648;
        $a[] = $strings ? "k" . $x : $x;
    }
    return $a;
}
function once(array $base): int {
    $a = $base;
    $a[] = $a[0];
    $t = hrtime(true);
    sort($a);
    return hrtime(true) - $t;
}
function best(int $n, bool $strings): int {
    $base = make($n, $strings);
    $best = PHP_INT_MAX;
    for ($r = 0; $r < 5; $r++) {
        $d = once($base);
        if ($d < $best) { $best = $d; }
    }
    return $best;
}
foreach ([false, true] as $strings) {
    // a loaded host can stall either sample: only a ratio that stays high on every attempt counts
    $verdict = "quadratic";
    for ($attempt = 0; $attempt < 4 && $verdict !== "ok"; $attempt++) {
        $small = best(5000, $strings);
        $large = best(40000, $strings);
        if ($large < $small * 30) { $verdict = "ok"; }
    }
    echo $verdict, "\n";
}
"#,
    );
    assert_eq!(out, "ok\nok\n");
}

/// `usort()` over a static or instance property, typed list or int-keyed typed hash, runs php's
/// zend_sort order and stores the sorted list back in the property's own layout (a hash property
/// used to crash on the write-back). Expected output is `php -n`'s for the same program with
/// untyped properties.
#[test]
fn test_usort_over_typed_properties_and_int_keyed_hashes_matches_php() {
    let out = compile_and_run(
        r##"<?php
class Bag {
    public static array<int> $sitems = [5, 3, 9, 1, 3];
    public array<int> $items = [4, 8, 2, 8, 6];
    public array<string> $words = ["pear", "fig", "apple", "fig"];
    public array<int, int> $hash = [7 => 30, 3 => 10, 9 => 20, 1 => 10];
    public static array<int, string> $shash = [7 => "b", 3 => "a", 9 => "c"];
}
$o = new Bag;
usort(Bag::$sitems, fn($a, $b) => $b <=> $a);
echo json_encode(Bag::$sitems), "\n";
usort(Bag::$shash, fn($a, $b) => strcmp($a, $b));
echo json_encode(Bag::$shash), "\n";
usort($o->items, fn($a, $b) => $a <=> $b);
echo json_encode($o->items), "\n";
usort($o->words, function ($a, $b) { echo "[$a,$b]"; return strcmp($a, $b); });
echo "\n", json_encode($o->words), "\n";
usort($o->hash, fn($a, $b) => $b <=> $a);
echo json_encode($o->hash), "\n";
$copy = $o->items;
usort($o->items, fn($a, $b) => $b <=> $a);
echo json_encode($o->items), json_encode($copy), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"[9,5,3,3,1]
["a","b","c"]
[2,4,6,8,8]
[pear,fig][apple,fig][pear,fig][fig,fig]
["apple","fig","fig","pear"]
[30,20,10,10]
[8,8,6,4,2][2,4,6,8,8]
"##
    );
}

/// `asort`/`arsort` over string-keyed hashes use the native hash sorter on the zend_sort engine:
/// ties keep their original order, and values php's loose comparison leaves in a cycle
/// (`2`, `"2"`, `true`, `"abc"`, null) land where php puts them.
#[test]
fn test_asort_over_string_keyed_hashes_matches_php() {
    let out = compile_and_run(
        r##"<?php
function build(int $n): array {
    $a = [];
    $x = 12345;
    for ($i = 0; $i < $n; $i++) { $x = ($x * 1103515245 + 12345) % 2147483648; $a["key" . $i] = $x % 9; }
    return $a;
}
$a = build(40); asort($a); echo json_encode($a), "\n";
$a = build(40); arsort($a); echo json_encode($a), "\n";
$m = ["a" => 3, "b" => "2", "c" => 2.5, "d" => null, "e" => true, "f" => "abc", "g" => 2, "h" => false, "i" => "2"];
asort($m); echo json_encode($m), "\n";
$m = ["a" => 3, "b" => "2", "c" => 2.5, "d" => null, "e" => true, "f" => "abc", "g" => 2, "h" => false, "i" => "2"];
arsort($m); echo json_encode($m), "\n";
$n = ["p" => [3, 1], "q" => [1, 2], "r" => [3], "s" => [1, 2]];
asort($n); echo json_encode($n), "\n";
$l = [[2, 1], [1], [1, 2], [0, 9, 9]];
asort($l); echo json_encode($l), "\n";
$o = [5 => "x", 3 => "a", 9 => "m", 1 => "a"];
asort($o); echo json_encode($o), "\n";
$s = ["b" => "1e1", "a" => "10", "c" => "9"];
asort($s); echo json_encode($s), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"{"key14":0,"key38":0,"key0":1,"key26":1,"key4":2,"key30":2,"key36":2,"key39":2,"key10":3,"key27":3,"key2":4,"key11":4,"key24":4,"key32":4,"key1":5,"key3":5,"key8":5,"key16":5,"key17":5,"key21":5,"key33":5,"key7":6,"key18":6,"key22":6,"key35":6,"key6":7,"key12":7,"key13":7,"key20":7,"key23":7,"key28":7,"key29":7,"key31":7,"key34":7,"key5":8,"key9":8,"key15":8,"key19":8,"key25":8,"key37":8}
{"key5":8,"key9":8,"key15":8,"key19":8,"key25":8,"key37":8,"key6":7,"key12":7,"key13":7,"key20":7,"key23":7,"key28":7,"key29":7,"key31":7,"key34":7,"key7":6,"key18":6,"key22":6,"key35":6,"key1":5,"key3":5,"key8":5,"key16":5,"key17":5,"key21":5,"key33":5,"key2":4,"key11":4,"key24":4,"key32":4,"key10":3,"key27":3,"key4":2,"key30":2,"key36":2,"key39":2,"key0":1,"key26":1,"key14":0,"key38":0}
{"d":null,"h":false,"b":"2","g":2,"i":"2","c":2.5,"a":3,"e":true,"f":"abc"}
{"a":3,"c":2.5,"b":"2","e":true,"f":"abc","g":2,"i":"2","d":null,"h":false}
{"r":[3],"q":[1,2],"s":[1,2],"p":[3,1]}
{"1":[1],"2":[1,2],"0":[2,1],"3":[0,9,9]}
{"3":"a","1":"a","9":"m","5":"x"}
{"c":"9","b":"1e1","a":"10"}
"##
    );
}
