//! Purpose:
//! Verifies the `$flags` argument of `sort()`, `rsort()`, `asort()` and `arsort()` against PHP.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected output of every fixture is the output of the PHP interpreter.
//! - Fixtures follow php-src's `ext/standard/tests/array` cases `{a,ar,r,}sort_basic`,
//!   `asort_variation5` and `arsort_variation10`.

use crate::support::*;

/// Every flag orders string and integer arrays, with and without keys.
#[test]
fn test_value_sorts_apply_every_flag() {
    let out = compile_and_run(
        r#"<?php
$strings = ["l" => "lemon", "o" => "orange", "O" => "Orange", "O1" => "Orange1", "o2" => "orange2", "O3" => "Orange3", "o20" => "orange20", "b" => "banana"];
$numerics = [1 => 100, 2 => 33, 3 => 555, 4 => 22];
foreach ([SORT_REGULAR, SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_NATURAL, SORT_NATURAL | SORT_FLAG_CASE, SORT_LOCALE_STRING, SORT_NUMERIC] as $flag) {
    $a = $strings; $b = $strings; $c = $strings; $d = $strings;
    sort($a, $flag); rsort($b, $flag); asort($c, $flag); arsort($d, $flag);
    echo $flag, " ", json_encode([$a, $b, $c, $d]), "\n";
    $e = $numerics; $f = $numerics; $g = $numerics; $h = $numerics;
    sort($e, $flag); rsort($f, $flag); asort($g, $flag); arsort($h, $flag);
    echo json_encode([$e, $f, $g, $h]), "\n";
}
"#,
    );
    assert_eq!(out, r#"0 [["Orange","Orange1","Orange3","banana","lemon","orange","orange2","orange20"],["orange20","orange2","orange","lemon","banana","Orange3","Orange1","Orange"],{"O":"Orange","O1":"Orange1","O3":"Orange3","b":"banana","l":"lemon","o":"orange","o2":"orange2","o20":"orange20"},{"o20":"orange20","o2":"orange2","o":"orange","l":"lemon","b":"banana","O3":"Orange3","O1":"Orange1","O":"Orange"}]
[[22,33,100,555],[555,100,33,22],{"4":22,"2":33,"1":100,"3":555},{"3":555,"1":100,"2":33,"4":22}]
2 [["Orange","Orange1","Orange3","banana","lemon","orange","orange2","orange20"],["orange20","orange2","orange","lemon","banana","Orange3","Orange1","Orange"],{"O":"Orange","O1":"Orange1","O3":"Orange3","b":"banana","l":"lemon","o":"orange","o2":"orange2","o20":"orange20"},{"o20":"orange20","o2":"orange2","o":"orange","l":"lemon","b":"banana","O3":"Orange3","O1":"Orange1","O":"Orange"}]
[[100,22,33,555],[555,33,22,100],{"1":100,"4":22,"2":33,"3":555},{"3":555,"2":33,"4":22,"1":100}]
10 [["banana","lemon","orange","Orange","Orange1","orange2","orange20","Orange3"],["Orange3","orange20","orange2","Orange1","orange","Orange","lemon","banana"],{"b":"banana","l":"lemon","o":"orange","O":"Orange","O1":"Orange1","o2":"orange2","o20":"orange20","O3":"Orange3"},{"O3":"Orange3","o20":"orange20","o2":"orange2","O1":"Orange1","o":"orange","O":"Orange","l":"lemon","b":"banana"}]
[[100,22,33,555],[555,33,22,100],{"1":100,"4":22,"2":33,"3":555},{"3":555,"2":33,"4":22,"1":100}]
6 [["Orange","Orange1","Orange3","banana","lemon","orange","orange2","orange20"],["orange20","orange2","orange","lemon","banana","Orange3","Orange1","Orange"],{"O":"Orange","O1":"Orange1","O3":"Orange3","b":"banana","l":"lemon","o":"orange","o2":"orange2","o20":"orange20"},{"o20":"orange20","o2":"orange2","o":"orange","l":"lemon","b":"banana","O3":"Orange3","O1":"Orange1","O":"Orange"}]
[[22,33,100,555],[555,100,33,22],{"4":22,"2":33,"1":100,"3":555},{"3":555,"1":100,"2":33,"4":22}]
14 [["banana","lemon","orange","Orange","Orange1","orange2","Orange3","orange20"],["orange20","Orange3","orange2","Orange1","orange","Orange","lemon","banana"],{"b":"banana","l":"lemon","o":"orange","O":"Orange","O1":"Orange1","o2":"orange2","O3":"Orange3","o20":"orange20"},{"o20":"orange20","O3":"Orange3","o2":"orange2","O1":"Orange1","o":"orange","O":"Orange","l":"lemon","b":"banana"}]
[[22,33,100,555],[555,100,33,22],{"4":22,"2":33,"1":100,"3":555},{"3":555,"1":100,"2":33,"4":22}]
5 [["Orange","Orange1","Orange3","banana","lemon","orange","orange2","orange20"],["orange20","orange2","orange","lemon","banana","Orange3","Orange1","Orange"],{"O":"Orange","O1":"Orange1","O3":"Orange3","b":"banana","l":"lemon","o":"orange","o2":"orange2","o20":"orange20"},{"o20":"orange20","o2":"orange2","o":"orange","l":"lemon","b":"banana","O3":"Orange3","O1":"Orange1","O":"Orange"}]
[[100,22,33,555],[555,33,22,100],{"1":100,"4":22,"2":33,"3":555},{"3":555,"2":33,"4":22,"1":100}]
1 [["lemon","orange","Orange","Orange1","orange2","Orange3","orange20","banana"],["lemon","orange","Orange","Orange1","orange2","Orange3","orange20","banana"],{"l":"lemon","o":"orange","O":"Orange","O1":"Orange1","o2":"orange2","O3":"Orange3","o20":"orange20","b":"banana"},{"l":"lemon","o":"orange","O":"Orange","O1":"Orange1","o2":"orange2","O3":"Orange3","o20":"orange20","b":"banana"}]
[[22,33,100,555],[555,100,33,22],{"4":22,"2":33,"1":100,"3":555},{"3":555,"1":100,"2":33,"4":22}]
"#);
}

/// Control characters, mixed case and octal keys sort as PHP orders them.
#[test]
fn test_value_sorts_keep_php_order_for_escapes_case_and_octals() {
    let out = compile_and_run(
        r#"<?php
$escapes = ["null" => null, "NULL" => NULL, "\a" => "\a", "\cx" => "\cx", "\e" => "\e", "\f" => "\f", "\n" => "\n", "\r" => "\r", "\t" => "\t", "\xhh" => "\xhh", "\ddd" => "\ddd", "\v" => "\v"];
$cases = ['l' => "lemoN", 'O' => "Orange", 'b' => "banana", 'a' => "apple", 'Te' => "Test", 'T' => "TTTT", 't' => "ttt", 'w' => "ww", 'x' => "x", 'X' => "X", 'o' => "oraNGe", 'B' => "BANANA"];
$octals = [01235 => 01235, 0321 => 0321, 0345 => 0345, 066 => 066, 0772 => 0772, 077 => 077, -066 => -066, -0345 => -0345, 0 => 0];
function check(array $array, int $flag): void {
    $a = $array; $b = $array; $c = $array; $d = $array;
    asort($a, $flag); arsort($b, $flag); sort($c, $flag); rsort($d, $flag);
    echo json_encode([$a, $b, $c, $d]), "\n";
}
foreach ([SORT_REGULAR, SORT_STRING, SORT_NUMERIC] as $flag) {
    check($escapes, $flag);
    check($cases, $flag);
    check($octals, $flag);
}
"#,
    );
    assert_eq!(out, r#"[{"null":null,"NULL":null,"\t":"\t","\n":"\n","\u000b":"\u000b","\f":"\f","\r":"\r","\u001b":"\u001b","\\a":"\\a","\\cx":"\\cx","\\ddd":"\\ddd","\\xhh":"\\xhh"},{"\\xhh":"\\xhh","\\ddd":"\\ddd","\\cx":"\\cx","\\a":"\\a","\u001b":"\u001b","\r":"\r","\f":"\f","\u000b":"\u000b","\n":"\n","\t":"\t","null":null,"NULL":null},[null,null,"\t","\n","\u000b","\f","\r","\u001b","\\a","\\cx","\\ddd","\\xhh"],["\\xhh","\\ddd","\\cx","\\a","\u001b","\r","\f","\u000b","\n","\t",null,null]]
[{"B":"BANANA","O":"Orange","T":"TTTT","Te":"Test","X":"X","a":"apple","b":"banana","l":"lemoN","o":"oraNGe","t":"ttt","w":"ww","x":"x"},{"x":"x","w":"ww","t":"ttt","o":"oraNGe","l":"lemoN","b":"banana","a":"apple","X":"X","Te":"Test","T":"TTTT","O":"Orange","B":"BANANA"},["BANANA","Orange","TTTT","Test","X","apple","banana","lemoN","oraNGe","ttt","ww","x"],["x","ww","ttt","oraNGe","lemoN","banana","apple","X","Test","TTTT","Orange","BANANA"]]
[{"-229":-229,"-54":-54,"0":0,"54":54,"63":63,"209":209,"229":229,"506":506,"669":669},{"669":669,"506":506,"229":229,"209":209,"63":63,"54":54,"0":0,"-54":-54,"-229":-229},[-229,-54,0,54,63,209,229,506,669],[669,506,229,209,63,54,0,-54,-229]]
[{"null":null,"NULL":null,"\t":"\t","\n":"\n","\u000b":"\u000b","\f":"\f","\r":"\r","\u001b":"\u001b","\\a":"\\a","\\cx":"\\cx","\\ddd":"\\ddd","\\xhh":"\\xhh"},{"\\xhh":"\\xhh","\\ddd":"\\ddd","\\cx":"\\cx","\\a":"\\a","\u001b":"\u001b","\r":"\r","\f":"\f","\u000b":"\u000b","\n":"\n","\t":"\t","null":null,"NULL":null},[null,null,"\t","\n","\u000b","\f","\r","\u001b","\\a","\\cx","\\ddd","\\xhh"],["\\xhh","\\ddd","\\cx","\\a","\u001b","\r","\f","\u000b","\n","\t",null,null]]
[{"B":"BANANA","O":"Orange","T":"TTTT","Te":"Test","X":"X","a":"apple","b":"banana","l":"lemoN","o":"oraNGe","t":"ttt","w":"ww","x":"x"},{"x":"x","w":"ww","t":"ttt","o":"oraNGe","l":"lemoN","b":"banana","a":"apple","X":"X","Te":"Test","T":"TTTT","O":"Orange","B":"BANANA"},["BANANA","Orange","TTTT","Test","X","apple","banana","lemoN","oraNGe","ttt","ww","x"],["x","ww","ttt","oraNGe","lemoN","banana","apple","X","Test","TTTT","Orange","BANANA"]]
[{"-229":-229,"-54":-54,"0":0,"209":209,"229":229,"506":506,"54":54,"63":63,"669":669},{"669":669,"63":63,"54":54,"506":506,"229":229,"209":209,"0":0,"-54":-54,"-229":-229},[-229,-54,0,209,229,506,54,63,669],[669,63,54,506,229,209,0,-54,-229]]
[{"null":null,"NULL":null,"\\a":"\\a","\\cx":"\\cx","\u001b":"\u001b","\f":"\f","\n":"\n","\r":"\r","\t":"\t","\\xhh":"\\xhh","\\ddd":"\\ddd","\u000b":"\u000b"},{"null":null,"NULL":null,"\\a":"\\a","\\cx":"\\cx","\u001b":"\u001b","\f":"\f","\n":"\n","\r":"\r","\t":"\t","\\xhh":"\\xhh","\\ddd":"\\ddd","\u000b":"\u000b"},[null,null,"\\a","\\cx","\u001b","\f","\n","\r","\t","\\xhh","\\ddd","\u000b"],[null,null,"\\a","\\cx","\u001b","\f","\n","\r","\t","\\xhh","\\ddd","\u000b"]]
[{"l":"lemoN","O":"Orange","b":"banana","a":"apple","Te":"Test","T":"TTTT","t":"ttt","w":"ww","x":"x","X":"X","o":"oraNGe","B":"BANANA"},{"l":"lemoN","O":"Orange","b":"banana","a":"apple","Te":"Test","T":"TTTT","t":"ttt","w":"ww","x":"x","X":"X","o":"oraNGe","B":"BANANA"},["lemoN","Orange","banana","apple","Test","TTTT","ttt","ww","x","X","oraNGe","BANANA"],["lemoN","Orange","banana","apple","Test","TTTT","ttt","ww","x","X","oraNGe","BANANA"]]
[{"-229":-229,"-54":-54,"0":0,"54":54,"63":63,"209":209,"229":229,"506":506,"669":669},{"669":669,"506":506,"229":229,"209":209,"63":63,"54":54,"0":0,"-54":-54,"-229":-229},[-229,-54,0,54,63,209,229,506,669],[669,506,229,209,63,54,0,-54,-229]]
"#);
}

/// Properties, static properties, elements, references and copies all take `$flags`.
#[test]
fn test_value_sort_flags_reach_every_receiver() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public array $items = ["img12", "img10", "IMG2", "img1"];
    public static array $shared = ["10", "9", "1a"];
}
function byRef(array &$list, int $flags): void { rsort($list, $flags); }
function byValue(array $list): string { sort($list, SORT_NATURAL); return implode(",", $list); }
$box = new Box;
sort($box->items, $argc > 0 ? SORT_NATURAL | SORT_FLAG_CASE : 0);
echo implode(",", $box->items), "\n";
rsort(Box::$shared, flags: SORT_STRING);
echo implode(",", Box::$shared), "\n";
$nested = ["k" => ["b10", "b9"]];
sort($nested["k"], SORT_NATURAL);
echo implode(",", $nested["k"]), "\n";
$list = ["10", "9", "1a"];
byRef($list, SORT_NUMERIC);
echo implode(",", $list), "\n";
echo byValue(["b10", "b9"]), "\n";
$original = [5 => "x10", 2 => "x9", 9 => "X1"];
$copy = $original;
sort($copy, SORT_STRING | SORT_FLAG_CASE);
echo json_encode([$copy, $original]), "\n";
$floats = [1.5, -2.0, 10.0];
rsort($floats, SORT_STRING);
echo json_encode($floats), "\n";
$rows = [[3, "x"], [1]];
asort($rows, SORT_NUMERIC);
echo json_encode($rows), "\n";
"#,
    );
    assert_eq!(out, r#"img1,IMG2,img10,img12
9,1a,10
b9,b10
10,9,1a
b9,b10
[["X1","x10","x9"],{"5":"x10","2":"x9","9":"X1"}]
[10,1.5,-2]
[[3,"x"],[1]]
"#);
}

/// A conversion that throws keeps every element, and objects follow PHP's casts.
#[test]
fn test_value_sort_flags_survive_a_throwing_conversion() {
    let out = compile_and_run(
        r#"<?php
class Name {
    public function __construct(private string $name) {}
    public function __toString(): string { if ($this->name === "boom") { throw new Exception("boom"); } return $this->name; }
}
for ($i = 0; $i < 3; $i++) {
    $list = ["b", new Name("boom"), "a"];
    try { sort($list, SORT_STRING); } catch (Exception $e) { echo $e->getMessage(), count($list), " "; }
    $hash = [1 => new Name("boom"), 2 => "q"];
    try { asort($hash, SORT_STRING); } catch (Exception $e) { echo $e->getMessage(), count($hash), " "; }
    $names = ["c", new Name("b10"), new Name("b9"), "a"];
    sort($names, SORT_NATURAL);
    foreach ($names as $name) { echo $name, ","; }
    echo "\n";
}
$objects = [new stdClass, "a"];
try { sort($objects, SORT_STRING); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$mixed = [new stdClass, 2, 0.5];
@sort($mixed, SORT_NUMERIC);
foreach ($mixed as $value) { echo " ", is_object($value) ? "object" : $value; }
echo "\n";
"#,
    );
    assert_eq!(out, r#"boom3 boom2 a,b9,b10,c,
boom3 boom2 a,b9,b10,c,
boom3 boom2 a,b9,b10,c,
Object of class stdClass could not be converted to string
 0.5 object 2
"#);
}

/// Keyed sorts of objects and arrays, which can compare as greater both ways, follow the
/// comparison schedule of PHP's `zend_sort()`, below and above its insertion-sort threshold.
#[test]
fn test_keyed_sorts_of_uncomparable_values_follow_php_order() {
    let source = r#"<?php
class A {} class B {} class C {}
function show(array $a): void { foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : var_export($v, true), " "; echo ";\n"; }
$h = ['x' => new A, 'y' => new B, 'z' => new C];
$t = $h; asort($t); show($t);
$t = $h; arsort($t); show($t);
$t = $h; sort($t); show($t);
$t = $h; rsort($t); show($t);
$h = ['a' => [2 => 1], 'b' => [1 => 1], 'c' => [3 => 1], 'd' => [0 => 5]];
asort($h); foreach ($h as $k => $v) echo $k; echo ";"; arsort($h); foreach ($h as $k => $v) echo $k; echo ";\n";
$h = [];
for ($i = 0; $i < 40; $i++) { $h["k$i"] = $i % 3 === 0 ? new A : ($i % 3 === 1 ? new B : [$i % 7]); }
asort($h); foreach ($h as $k => $v) echo $k, " "; echo ";\n";
arsort($h); foreach ($h as $k => $v) echo $k, " "; echo ";\n";
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"y:B z:C x:A ;
x:A y:B z:C ;
0:B 1:C 2:A ;
0:A 1:B 2:C ;
dbca;dbca;
k14 k35 k8 k29 k2 k23 k17 k38 k11 k32 k5 k26 k20 k1 k4 k7 k10 k13 k16 k19 k0 k3 k9 k22 k25 k12 k28 k31 k34 k6 k15 k18 k21 k24 k27 k30 k37 k33 k36 k39 ;
k0 k3 k22 k25 k28 k31 k34 k9 k6 k15 k21 k24 k27 k30 k37 k12 k18 k33 k36 k39 k1 k4 k7 k10 k13 k16 k19 k20 k5 k26 k11 k32 k17 k38 k2 k23 k8 k29 k14 k35 ;
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `asort()` and `arsort()` keep keys on a list assigned over a previously sorted name, and on
/// a list of arrays.
#[test]
fn test_value_sorts_of_reassigned_lists_and_lists_of_arrays() {
    let source = r#"<?php
function sh(array $x): void { foreach ($x as $k => $v) echo $k, ':', is_array($v) ? json_encode($v) : $v, ' '; echo ";\n"; }
function run(): void {
    $a = ["10", 9, "abc"];
    $b = $a; asort($b); sh($b);
    $b = $a; arsort($b); sh($b);
    $s = ["x", "b"];
    $t = $s; asort($t); $t = $s; asort($t); sh($t);
    $t = $s; arsort($t, SORT_STRING); sh($t);
    $i = [3, 1, 2];
    $j = $i; asort($j); $j = $i; arsort($j); sh($j); sh($i);
    $n = [[2], [1], [3]];
    $m = $n; asort($m); sh($m); $m = $n; arsort($m); sh($m); sh($n);
    $f = [1.5, 0.5];
    $g = $f; asort($g); $g = $f; arsort($g); sh($g);
}
run();
$z = [[2], [1]]; asort($z); sh($z); $z[] = [0]; arsort($z); sh($z);
for ($r = 0; $r < 3; $r++) { $w = ["q" . $r, "p" . $r]; asort($w); sh($w); }
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"1:9 0:10 2:abc ;
2:abc 0:10 1:9 ;
1:b 0:x ;
0:x 1:b ;
0:3 2:2 1:1 ;
0:3 1:1 2:2 ;
1:[1] 0:[2] 2:[3] ;
2:[3] 0:[2] 1:[1] ;
0:[2] 1:[1] 2:[3] ;
0:1.5 1:0.5 ;
1:[1] 0:[2] ;
0:[2] 1:[1] 2:[0] ;
1:p0 0:q0 ;
1:p1 0:q1 ;
1:p2 0:q2 ;
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The value sorts accept lists of booleans, and `SORT_NUMERIC` and `(float)` cast an array by
/// its emptiness, compiled and in `eval()`.
#[test]
fn test_value_sorts_of_booleans_and_numeric_casts_of_arrays() {
    let source = r#"<?php
function sh(array $x): void { foreach ($x as $k => $v) echo $k, ':', var_export($v, true), ' '; echo ";\n"; }
function run(int $f): void {
    $a = [true, false, true]; sort($a); sh($a); rsort($a); sh($a);
    sort($a, SORT_NUMERIC); sh($a); rsort($a, SORT_STRING); sh($a); sort($a, $f); sh($a);
    $b = [true, false, true]; asort($b); sh($b); arsort($b); sh($b); asort($b, SORT_STRING); sh($b); arsort($b, $f); sh($b);
}
run(0); run(1); run(2);
$m = [[1], 0.5, [], 2, -1.0]; sort($m, SORT_NUMERIC); echo json_encode($m), ";\n"; rsort($m, SORT_NUMERIC); echo json_encode($m), ";\n";
function c(mixed $v): void { var_dump((float) $v, floatval($v)); }
c([1]); c([]); c(["a" => 1]); c([[]]);
eval('$m = [[1], 0.5, [], 2]; sort($m, SORT_NUMERIC); echo json_encode($m), ";\n";');
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"0:false 1:true 2:true ;
0:true 1:true 2:false ;
0:false 1:true 2:true ;
0:true 1:true 2:false ;
0:false 1:true 2:true ;
1:false 0:true 2:true ;
0:true 2:true 1:false ;
1:false 0:true 2:true ;
0:true 2:true 1:false ;
0:false 1:true 2:true ;
0:true 1:true 2:false ;
0:false 1:true 2:true ;
0:true 1:true 2:false ;
0:false 1:true 2:true ;
1:false 0:true 2:true ;
0:true 2:true 1:false ;
1:false 0:true 2:true ;
0:true 2:true 1:false ;
0:false 1:true 2:true ;
0:true 1:true 2:false ;
0:false 1:true 2:true ;
0:true 1:true 2:false ;
0:false 1:true 2:true ;
1:false 0:true 2:true ;
0:true 2:true 1:false ;
1:false 0:true 2:true ;
0:true 2:true 1:false ;
[-1,[],0.5,[1],2];
[2,[1],0.5,[],-1];
float(1)
float(1)
float(0)
float(0)
float(1)
float(1)
float(1)
float(1)
[[],0.5,[1],2];
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `asort()` and `arsort()` keep keys when the array is a property, a static element or a nested
/// element rather than a plain local.
#[test]
fn test_value_sorts_keep_keys_through_references_to_places() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class O { public array $items = ["b", "a"]; public static array $map = ["k" => [3, 1]]; }
$o = new O; asort($o->items); echo json_encode($o->items), "\n";
asort(O::$map["k"]); echo json_encode(O::$map), "\n";
$n = ["k" => ["b", "a"]]; asort($n["k"]); echo json_encode($n), "\n";
$m = ["k" => [3, 1], "z" => 5]; arsort($m["k"], SORT_STRING); echo json_encode($m), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "{\"1\":\"a\",\"0\":\"b\"}\n{\"k\":{\"1\":1,\"0\":3}}\n{\"k\":{\"1\":\"a\",\"0\":\"b\"}}\n{\"k\":[3,1],\"z\":5}\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A key-preserving sort in an operand that may be skipped keeps keys when it runs and leaves
/// the list usable when it does not.
#[test]
fn test_value_sorts_in_skippable_operands() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(bool $c): void { $a = ["b", "a"]; $c ? asort($a) : 0; echo json_encode($a); $a[] = "z"; echo json_encode($a), "\n"; }
f(true); f(false);
function g(int $m): void { $x = ["b", "a"]; $r = match ($m) { 1 => asort($x), 2 => arsort($x), default => false }; echo json_encode($x), "\n"; }
g(1); g(2); g(3);
function h(bool $c): void { $x = ["b", "a"]; $y = &$x; $c && asort($y); echo json_encode($x), json_encode($y), "\n"; }
h(true); h(false);
$e = ["b", "a"]; for ($i = 0; $i < 2; $i++) { $i && asort($e); } echo json_encode($e), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "{\"1\":\"a\",\"0\":\"b\"}{\"1\":\"a\",\"0\":\"b\",\"2\":\"z\"}\n",
            "[\"b\",\"a\"][\"b\",\"a\",\"z\"]\n",
            "{\"1\":\"a\",\"0\":\"b\"}\n[\"b\",\"a\"]\n[\"b\",\"a\"]\n",
            "{\"1\":\"a\",\"0\":\"b\"}{\"1\":\"a\",\"0\":\"b\"}\n",
            "[\"b\",\"a\"][\"b\",\"a\"]\n",
            "{\"1\":\"a\",\"0\":\"b\"}\n",
        )
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Assigning a new list over a name a key-preserving sort promoted releases the sorted hash.
#[test]
fn test_reassigning_a_sorted_local_does_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(): void {
    $k = [3, 1]; asort($k); $k = [30, 4]; asort($k); echo json_encode($k), "\n";
    $j = [3, 1]; krsort($j); $j = [5 => 1]; echo json_encode($j), "\n";
}
f(); f();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "{\"1\":4,\"0\":30}\n{\"5\":1}\n".repeat(2));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `SORT_NUMERIC` compares an object through its own numeric cast when its class has one, in
/// compiled and evaluated code alike, instead of PHP's 1.0 for a plain object.
#[test]
fn test_numeric_sort_uses_an_internal_class_numeric_cast() {
    let out = compile_and_run(
        r#"<?php
function texts(array $items): string { $out = ""; foreach ($items as $item) $out .= (string) $item . ","; return $out; }
$a = [new SimpleXMLElement("<a>20</a>"), new SimpleXMLElement("<a>3</a>")];
sort($a, SORT_NUMERIC);
echo texts($a), "\n";
$m = [new SimpleXMLElement("<a>20</a>"), 5, "7"];
rsort($m, SORT_NUMERIC);
echo texts($m), "\n";
eval('asort($m, SORT_NUMERIC); echo texts($m), "\n";');
"#,
    );
    assert_eq!(out, "3,20,\n20,7,5,\n5,7,20,\n");
}

/// Flagged value sorts keep applying `$flags` on every comparison after `__toString()` has run.
#[test]
fn test_flags_survive_conversions_between_comparisons() {
    let out = compile_and_run(
        r#"<?php
class Label {
    public function __construct(public string $text) {}
    public function __toString(): string {
        $a = $this->text; $b = strtoupper($a); $c = strtolower($b); $d = strrev($c); $e = strrev($d);
        return str_replace("?", "", $e . "?");
    }
}
$a = [new Label("b10"), new Label("B2"), new Label("a3"), new Label("A20"), new Label("c1")];
asort($a, SORT_NATURAL | SORT_FLAG_CASE);
foreach ($a as $key => $label) echo $key, ":", $label, " ";
"#,
    );
    assert_eq!(out, "2:a3 3:a20 1:b2 0:b10 4:c1 ");
}

/// A conversion that rewrites a by-reference element, even the object being converted, leaves
/// the sort comparing the current value instead of freed storage.
#[test]
fn test_value_sorts_reread_references_a_conversion_rewrites() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C {
    public function __construct(public string $name, public Closure $hook) {}
    public function __toString(): string { ($this->hook)(); return $this->name; }
}
function rewritten_string(): void {
    $x = str_repeat("a", 40);
    $hook = function () use (&$x) { $x = str_repeat("z", 40); };
    $a = [new C("m", $hook), &$x];
    sort($a);
    foreach ($a as $v) echo is_string($v) ? $v[0] : "obj", " ";
}
function dropped_receiver(): void {
    $o = null;
    $hook = function () use (&$o) { $o = str_repeat("k", 40); };
    $o = new C(str_repeat("m", 40), $hook);
    $a = [&$o, "b"];
    sort($a);
    foreach ($a as $v) echo is_string($v) ? $v[0] : "obj", " ";
}
rewritten_string();
dropped_receiver();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "obj z b k ");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `SORT_NUMERIC` compares two large integers as doubles, so values that round to the same
/// double keep their order, while `SORT_REGULAR` still tells them apart.
#[test]
fn test_numeric_sort_compares_large_integers_as_doubles() {
    let out = compile_and_run(
        r#"<?php
$a = [9007199254740993, 9007199254740992]; sort($a, SORT_NUMERIC); echo implode(",", $a), "\n";
$d = [9007199254740993, 9007199254740992]; sort($d); echo implode(",", $d), "\n";
eval('$e = [9007199254740993, 9007199254740992]; sort($e, SORT_NUMERIC); echo implode(",", $e), "\n";');
"#,
    );
    assert_eq!(
        out,
        "9007199254740993,9007199254740992\n9007199254740992,9007199254740993\n9007199254740993,9007199254740992\n",
    );
}

/// Under every `$flags` family, natively and in `eval()`, a `__toString()` that writes through a
/// reference is seen by the comparison that called it, which reads the reference afterwards.
#[test]
fn test_flagged_sorts_reread_references_after_converting_the_other_operand() {
    let body = r#"function run(int $f): void {
    $x = "a"; $hook = function () use (&$x) { $x = "z"; };
    $b = [new C($hook), &$x]; sort($b, $f); echo gettype($b[0]), " ";
    $x = "a"; $c = ["k" => new C($hook), "l" => &$x]; asort($c, $f); echo implode(",", array_keys($c)), " ";
    $x = "a"; $d = [new C($hook), &$x]; rsort($d, $f); echo gettype($d[0]), "|";
}
foreach ([0, 2, 6, 5] as $f) run($f);
"#;
    let class = r#"class C {
    public function __construct(public Closure $hook) {}
    public function __toString(): string { ($this->hook)(); return "m"; }
}
"#;
    let expected = "object k,l string|".repeat(4);
    let out = compile_and_run_with_heap_debug(&format!("<?php\n{class}{body}"));
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    let in_eval = body.replace('\'', "\\'").replace("function run", "function run_in_eval").replace("run($f)", "run_in_eval($f)");
    assert_eq!(compile_and_run(&format!("<?php\n{class}eval('{in_eval}');\n")), expected);
}

/// A NaN compares as greater in both directions, so the order under `SORT_NUMERIC` follows
/// PHP's comparison schedule.
#[test]
fn test_numeric_sorts_follow_php_comparison_schedule_with_nan() {
    let out = compile_and_run(
        r#"<?php
$a = ["a" => NAN, "b" => NAN, "c" => NAN]; asort($a, SORT_NUMERIC); echo implode(array_keys($a)), " ";
$b = ["a" => NAN, "b" => NAN, "c" => NAN]; arsort($b, SORT_NUMERIC); echo implode(array_keys($b)), " ";
$c = [NAN, 1.0, NAN, 0.5]; sort($c, SORT_NUMERIC);
foreach ($c as $v) echo is_nan($v) ? "n" : $v, ",";
"#,
    );
    assert_eq!(out, "bca abc 0.5,1,n,n,");
}

/// `SORT_NUMERIC` in `eval()` casts a compiled closure to 1.0, so it follows a smaller float.
#[test]
fn test_eval_sort_numeric_casts_a_compiled_closure_to_one() {
    let out = compile_and_run(
        r#"<?php
$f = function () { return 1; };
$code = '$a = [$f, 0.5]; @sort($a, SORT_NUMERIC);
echo is_float($a[0]) ? "float" : "other", ";", $a[1] instanceof Closure ? "closure" : "other";';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "float;closure");
}

/// A string-flag sort in `eval()` raises PHP's catchable `Error` on a compiled closure instead
/// of comparing it as the empty string, and `natsort()` does the same.
#[test]
fn test_eval_string_sort_throws_on_a_compiled_closure() {
    let out = compile_and_run(
        r#"<?php
$f = function () { return 1; };
$code = 'foreach ([SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_LOCALE_STRING] as $flag) {
    try { $a = [$f, "x"]; sort($a, $flag); echo "no;"; } catch (Error $e) { echo $e->getMessage(), ";"; }
}
try { $a = [$f, "x"]; natsort($a); echo "no"; } catch (Error $e) { echo "nat"; }';
eval($argc > 0 ? $code : '');
"#,
    );
    let message = "Object of class Closure could not be converted to string;";
    assert_eq!(out, format!("{}nat", message.repeat(3)));
}

/// A regular sort in `eval()` reads a referenced number again after the conversion notice of
/// the object beside it reached an error handler that changed the number.
#[test]
fn test_eval_sort_reads_a_referenced_number_after_the_notice() {
    let out = compile_and_run(
        r#"<?php
$code = '$n = 2; $o = new stdClass;
set_error_handler(function ($no, $message) use (&$n) { $n = 0; return true; });
foreach (["sort", "rsort", "asort", "arsort"] as $sort) {
    $n = 2; $a = [$o, &$n]; $sort($a);
    foreach ($a as $v) echo is_object($v) ? "o" : $v;
    echo ";";
}';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "0o;o0;0o;o0;");
}

/// A comparison in `eval()` reads a referenced number again after the conversion notice of a
/// compiled closure beside it reached an error handler that changed the number.
#[test]
fn test_eval_comparison_reads_a_referenced_number_after_a_closure_notice() {
    let out = compile_and_run(
        r#"<?php
$code = '$n = 2; $f = function () { return 1; };
set_error_handler(function ($no, $message) use (&$n) { $n = 0; return true; });
echo $f < $n ? "T" : "F";
$n = 2; echo $n >= $f ? "T" : "F";
$n = 2; echo $f == $n ? "T" : "F";
$n = 2; echo $n <=> $f;';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "FFF-1");
}

/// Verifies that a numeric sort retried after its right operand threw keeps the number it
/// already had for the left one, even when the handler rewrote it through a reference.
#[test]
fn test_numeric_sort_retry_keeps_the_left_number() {
    let out = compile_and_run(
        r#"<?php
function run() {
    $x = 0.5;
    $a = [&$x, new stdClass];
    set_error_handler(function () use (&$x) { $x = 2; throw new Exception("boom"); });
    try { sort($a, SORT_NUMERIC); } catch (Exception $e) { echo $e->getMessage(), " "; }
    restore_error_handler();
    echo is_object($a[0]) ? "object" : "number", "|";
}
run();
eval('$x = 0.5; $a = [&$x, new stdClass]; set_error_handler(function () use (&$x) { $x = 2; throw new Exception("boom"); }); try { sort($a, SORT_NUMERIC); } catch (Exception $e) { echo $e->getMessage(), " "; } restore_error_handler(); echo is_object($a[0]) ? "object" : "number", "|";');
"#,
    );
    assert_eq!(out, "boom number|boom number|");
}
