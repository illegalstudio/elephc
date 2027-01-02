//! Purpose:
//! Verifies the array ordering builtins inside `eval()` against PHP's results.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected output of every fixture is the output of the PHP interpreter.
//! - PHP's comparison of mixed values is not transitive, so these results also depend on the
//!   sequence of comparisons, which follows `Zend/zend_sort.c`.
//! - Fixtures follow php-src's `ext/standard/tests/array` cases `sort_variation11`,
//!   `sort_object1`, `sort_object2`, `usort_stability`, `asort_stability` and `bug50006`.

use crate::support::*;

/// Numbers, strings, null, booleans and arrays sort together, for arrays on both sides of the
/// 16-element limit between insertion and partitioning.
#[test]
fn test_eval_sort_orders_mixed_values() {
    let source = r#"<?php
$c = $argc > 0 ? 'function show($a) { foreach ($a as $k => $v) { echo $k, "=", is_object($v) ? get_class($v) : json_encode($v), " "; } echo "\n"; }
$mixed_values = array(array(), array(array(33, -5, 6), array(11), array(22, -55), array()), -4, "4", 4.00, "b", "5", -2, -2.0, -2.98989, "-.9", "True", "", NULL, "ab", "abcd", 0.0, -0, "abcd\x00abcd\x00abcd", "", true, false);
foreach (["sort", "rsort", "asort", "arsort"] as $f) { $t = $mixed_values; echo $f, json_encode($f($t)), " "; show($t); }
$t = [3, "10", 9, "abc", 1.5]; sort($t); show($t);
$pool = [null, true, false, 0, -1, 7, 2.5, "a", "10", "9", "", "abc", " 1", "1e1", [], [1], [1, 2], ["k" => 1], INF, new stdClass]; $s = 5;
foreach (["sort", "rsort", "asort", "arsort"] as $f) { foreach ([2, 3, 4, 5, 6, 16, 17, 45] as $n) { $t = []; for ($i = 0; $i < $n; $i++) { $s = ($s * 1103515245 + 12345) % 2147483648; $t[] = $pool[($s >> 8) % 19]; } $f($t); $o = ""; foreach ($t as $k => $v) { $o .= $k . (is_float($v) ? "f" . $v : json_encode($v)); } echo md5($o), "\n"; } }' : '';
eval($c);
"#;
    assert_eq!(compile_and_run(source), concat!(
        "sorttrue 0=\"\" 1=null 2=\"\" 3=0 4=false 5=-4 6=-2.98989 7=-2 8=-2 9=\"-.9\" 10=0 11=\"4\" 12=4 13=\"5\" 14=\"True\" 15=\"ab\" 16=\"abcd\" 17=\"abcd\\u0000abcd\\u0000abcd\" 18=\"b\" 19=[] 20=[[33,-5,6],[11],[22,-55],[]] 21=true \n",
        "rsorttrue 0=[[33,-5,6],[11],[22,-55],[]] 1=[] 2=\"b\" 3=\"abcd\\u0000abcd\\u0000abcd\" 4=\"abcd\" 5=\"ab\" 6=\"True\" 7=\"5\" 8=\"4\" 9=4 10=\"-.9\" 11=-2 12=-2 13=-2.98989 14=true 15=\"\" 16=null 17=0 18=0 19=-4 20=\"\" 21=false \n",
        "asorttrue 12=\"\" 13=null 19=\"\" 16=0 21=false 2=-4 9=-2.98989 7=-2 8=-2 10=\"-.9\" 17=0 3=\"4\" 4=4 6=\"5\" 11=\"True\" 14=\"ab\" 15=\"abcd\" 18=\"abcd\\u0000abcd\\u0000abcd\" 5=\"b\" 0=[] 1=[[33,-5,6],[11],[22,-55],[]] 20=true \n",
        "arsorttrue 1=[[33,-5,6],[11],[22,-55],[]] 0=[] 5=\"b\" 18=\"abcd\\u0000abcd\\u0000abcd\" 15=\"abcd\" 14=\"ab\" 11=\"True\" 6=\"5\" 3=\"4\" 4=4 10=\"-.9\" 7=-2 8=-2 9=-2.98989 20=true 12=\"\" 13=null 16=0 17=0 2=-4 19=\"\" 21=false \n",
        "0=1.5 1=3 2=9 3=\"10\" 4=\"abc\" \n",
        "de402e4df81c7db25e312e6a833efb29\n",
        "9f1fe653917fe24c2ee524209481f17c\n",
        "bbf3baa9bc3a02b12005d0352688b478\n",
        "7c52db336db645402466e8255518fd3e\n",
        "4d186f82a77dfb83b050dcb641a8948d\n",
        "a6cace9a546665d81aeaf9b63d4c1680\n",
        "9dedaf0d71387dab7a4deac24574834d\n",
        "008820679c936153e25bfb53e55db8e7\n",
        "d63527937189e3a02bf4c989a4f4c13b\n",
        "c81ba6a311408f79c24392233c03d4d7\n",
        "63b6bb23fb0b87483f88b3f4035545c8\n",
        "7d299637f7a85c89a0fb1baac8592496\n",
        "70ae3aba1b92ef67fef48355f730f737\n",
        "f05802ec30d1138d940dc45dbd2559cc\n",
        "f6440497448516485470214f620f0f88\n",
        "c4dd76980563a49075602887bb4a6c03\n",
        "14d31946c1efb5bea5cde23abbed76a0\n",
        "ac047d92c8cf1ea0aba611478893b733\n",
        "2054b2f8103b9d9aefc418828f59d0ab\n",
        "2233d0656b1d2bfcefed6dec4a65fb66\n",
        "263dedf2a1d62e184b0ea3d8b9e5baf8\n",
        "eba345fff3c84b0c25e73ef1d2cd5a3a\n",
        "2d41c9cf7df492a912f9258af6ec00c6\n",
        "63dae3bb647f8ba92b68a65870896e4a\n",
        "096423aa64035969da187bcd8f3f3f36\n",
        "1386270a566134f4978e65eda90583e6\n",
        "a742888d7f6070340a46a266738121f1\n",
        "9d62bfd8c23f6c1118a0fc3193206ab1\n",
        "590b4da010dc804a5bc562c24b1a4046\n",
        "7255576515630eea26545731be5ddf35\n",
        "611425ac3d286851bef801cecc0dbb8e\n",
        "42614363c5aaa88378967d92a8600f26\n",
    ));
}

/// Objects sort by their properties, and against strings by their `__toString()`, whether their
/// class is compiled or declared in the fragment.
#[test]
fn test_eval_sort_orders_objects() {
    let source = r#"<?php
class for_integer_sort { public $public_class_value; private $private_class_value; protected $protected_class_value;
  function __construct($value1, $value2 = 0, $value3 = 0) { $this->public_class_value = $value1; $this->private_class_value = $value2; $this->protected_class_value = $value3; } }
class for_string_sort { public $class_value; function __construct($value) { $this->class_value = $value; } function __toString() { return (string) $this->class_value; } }
$c = $argc > 0 ? 'class ES { public $class_value; function __construct($v) { $this->class_value = $v; } function __toString(): string { return "k" . $this->class_value; } }
function show($a, $p) { foreach ($a as $k => $v) { echo $k, "=", is_object($v) ? json_encode($v->$p) : json_encode($v), " "; } echo "\n"; }
foreach (["sort", "rsort", "asort", "arsort"] as $f) {
  $t = [new for_integer_sort(11), new for_integer_sort(66), new for_integer_sort(23), new for_integer_sort(-5), new for_integer_sort(0.001), new for_integer_sort(0)]; $f($t); show($t, "public_class_value");
  $t = [new for_integer_sort(11,33,30), new for_integer_sort(66,44,4), new for_integer_sort(66,-5,5), new for_integer_sort(66,-5,0.1)]; $f($t); show($t, "public_class_value");
  $t = [new for_string_sort("axx"), new for_string_sort("t"), new for_string_sort("w"), new for_string_sort("py"), new for_string_sort("apple"), new for_string_sort("Orange"), new for_string_sort("Lemon"), new for_string_sort("aPPle")]; $f($t); show($t, "class_value");
  $t = [new for_string_sort("s10"), "s9", new for_string_sort("a"), "m"]; $f($t); show($t, "class_value"); $t = [new ES(2), "k1", new ES(10), "k11"]; $f($t); show($t, "class_value"); }
foreach (["natsort", "natcasesort"] as $f) { $t = [new for_string_sort("Img10"), "img9", new ES(2), -5, -3, "K1", "img12"]; $f($t); show($t, "class_value"); }
$o = new stdClass; $o->p = [new ES(2), "k1", 5]; sort($o->p); show($o->p, "class_value"); $n = [[3, "b", 1.5]]; rsort($n[0]); show($n[0], "x");' : '';
eval($c);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        "0=-5 1=0 2=0.001 3=11 4=23 5=66 \n",
        "0=11 1=66 2=66 3=66 \n",
        "0=\"Lemon\" 1=\"Orange\" 2=\"aPPle\" 3=\"apple\" 4=\"axx\" 5=\"py\" 6=\"t\" 7=\"w\" \n",
        "0=\"a\" 1=\"m\" 2=\"s10\" 3=\"s9\" \n",
        "0=\"k1\" 1=2 2=10 3=\"k11\" \n",
        "0=66 1=23 2=11 3=0.001 4=0 5=-5 \n",
        "0=66 1=66 2=66 3=11 \n",
        "0=\"w\" 1=\"t\" 2=\"py\" 3=\"axx\" 4=\"apple\" 5=\"aPPle\" 6=\"Orange\" 7=\"Lemon\" \n",
        "0=\"s9\" 1=\"s10\" 2=\"m\" 3=\"a\" \n",
        "0=10 1=2 2=\"k11\" 3=\"k1\" \n",
        "3=-5 5=0 4=0.001 0=11 2=23 1=66 \n",
        "0=11 3=66 2=66 1=66 \n",
        "6=\"Lemon\" 5=\"Orange\" 7=\"aPPle\" 4=\"apple\" 0=\"axx\" 3=\"py\" 1=\"t\" 2=\"w\" \n",
        "2=\"a\" 3=\"m\" 0=\"s10\" 1=\"s9\" \n",
        "1=\"k1\" 0=2 2=10 3=\"k11\" \n",
        "1=66 2=23 0=11 4=0.001 5=0 3=-5 \n",
        "1=66 2=66 3=66 0=11 \n",
        "2=\"w\" 1=\"t\" 3=\"py\" 0=\"axx\" 4=\"apple\" 7=\"aPPle\" 5=\"Orange\" 6=\"Lemon\" \n",
        "1=\"s9\" 0=\"s10\" 3=\"m\" 2=\"a\" \n",
        "2=10 0=2 3=\"k11\" 1=\"k1\" \n",
        "4=-3 3=-5 0=\"Img10\" 5=\"K1\" 1=\"img9\" 6=\"img12\" 2=2 \n",
        "4=-3 3=-5 1=\"img9\" 0=\"Img10\" 6=\"img12\" 5=\"K1\" 2=2 \n",
        "0=5 1=\"k1\" 2=2 \n",
        "0=\"b\" 1=3 2=1.5 \n",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Sorting a variable, a property, an element or a reference releases every temporary, also when
/// a comparison throws or replaces the sorted array, and keeps shared references.
#[test]
fn test_eval_sort_owns_its_entries() {
    let source = r#"<?php
$c = $argc > 0 ? 'class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~", $this->n, " "; } }
class Cmp { function by($a, $b) { return $a->n <=> $b->n; } static function st($a, $b) { return $b->n <=> $a->n; } }
class T { public $m; function __construct($m) { $this->m = $m; } function __toString(): string { global $a; $a = [1]; if ($this->m == "boom") throw new RuntimeException($this->m); return $this->m; } }
function show($a) { foreach ($a as $k => $v) { echo $k, "=", $v->n, " "; } echo "\n"; }
$a = [new D(3), new D(1), new D(2)]; $cb = function($a, $b) { return $a->n <=> $b->n; };
usort($a, $cb); show($a); uasort($a, [new Cmp, "st"]); show($a); usort($a, "Cmp::st"); show($a); uasort($a, [new Cmp, "by"]); show($a); call_user_func_array("usort", [&$a, $cb]); show($a); sort($a); show($a); rsort($a); show($a); shuffle($a); echo count($a), " "; sort($a);
try { usort($a, function($x, $y) { $GLOBALS["a"] = [1]; throw new Exception("e"); }); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$a = [new T("k"), "b" . strrev("b"), new T("a")]; sort($a); foreach ($a as $v) { echo is_object($v) ? $v->m : $v, " "; } echo "\n";
$a = [new T("boom"), "b" . strrev("b")]; try { sort($a); } catch (RuntimeException $e) { echo $e->getMessage(), " "; } try { $b = [new T("boom"), "x"]; natsort($b); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
$a = ["b" => 1, "a" => 2, "c" => 0]; uksort($a, function($x, $y) { return strcmp($x, $y) . ""; }); echo json_encode($a), "\n"; ksort($a, 2); krsort($a); echo json_encode($a), "\n";
$o = new stdClass; $o->i = [2, 1, "a"]; sort($o->i); usort($o->i, "strcmp"); $n = [[2, 1]]; sort($n[0]); $f = "sort"; $r = [&$n[0]]; $f(...$r); echo json_encode([$o->i, $n]), "\n";
$x = 5; $y = 1; $r = [3, &$x, &$y, 2]; sort($r); $x = 0; echo json_encode($r), "\n"; $r = ["q" => &$y, "r" => 0]; asort($r); $y = 9; echo json_encode($r), "\n";' : '';
eval($c);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        "0=1 1=2 2=3 \n",
        "2=3 1=2 0=1 \n",
        "0=3 1=2 2=1 \n",
        "2=1 1=2 0=3 \n",
        "0=1 1=2 2=3 \n",
        "0=1 1=2 2=3 \n",
        "0=3 1=2 2=1 \n",
        "3 e\n",
        "~1 ~2 ~3 a bb k \n",
        "boom boom\n",
        "{\"a\":2,\"b\":1,\"c\":0}\n",
        "{\"c\":0,\"b\":1,\"a\":2}\n",
        "[[1,2,\"a\"],[[1,2]]]\n",
        "[1,2,3,0]\n",
        "{\"r\":0,\"q\":9}\n",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `usort()` is stable, calls back in the same order as PHP and truncates a fractional answer.
#[test]
fn test_eval_user_sort_follows_the_php_schedule() {
    let source = r#"<?php
$c = $argc > 0 ? '$array = range(0, 2000); usort($array, function($a, $b) { return 0; }); echo json_encode($array === range(0, 2000));
$array = $orig = array_fill(0, 1000, null); asort($array); echo json_encode($array === $orig); arsort($array); echo json_encode($array === $orig), "\n";
function magic_sort_cmp($a, $b) { $a = substr($a, 1); $b = substr($b, 1); if (!$a) return $b ? -1 : 0; if (!$b) return 1; return magic_sort_cmp($a, $b); }
$data = ["bar-bazbazbaz." => 0, "bar-bazbazbaz-" => 0, "foo" => 0]; uksort($data, "magic_sort_cmp"); echo json_encode($data), "\n";
$t = [3, 1, 2]; usort($t, function($a, $b) { return 0.5; }); echo json_encode($t), "\n";
foreach ([5, 12, 60, 1100] as $c) { $b = []; for ($i = 0; $i < $c; $i++) { $b[] = ($i * 7919) % 53; } $n = 0; $h = 0; usort($b, function($x, $y) use (&$n, &$h) { $n++; $h = ($h * 31 + $x * 53 + $y) % 1000003; return $y <=> $x; }); echo $n, " ", $h, " ", $b[0], $b[$c - 1], "\n"; }' : '';
eval($c);
"#;
    assert_eq!(compile_and_run(source), r#"truetruetrue
{"foo":0,"bar-bazbazbaz.":0,"bar-bazbazbaz-":0}
[3,1,2]
8 876040 440
38 345021 480
310 519494 520
11397 219017 520
"#);
}

/// Enum cases go after every other value, except null.
#[test]
fn test_eval_sort_moves_enum_cases_last() {
    let source = r#"<?php
enum N { case X; case Y; }
$c = $argc > 0 ? 'enum EE: string { case P = "p"; }
function show($a) { foreach ($a as $k => $v) { echo $k, "=", is_object($v) ? get_class($v) : json_encode($v), " "; } echo "\n"; }
$l = [[N::X, 3, "a"], [EE::P, 3, "a", null], [3, N::X, "a", 1, true], [[1], EE::P, 0], [null, EE::P, false, 4]];
foreach ($l as $a) { foreach (["sort", "rsort", "asort", "arsort"] as $f) { $b = $a; $f($b); show($b); } }
$p = [N::X, N::Y, N::X, N::Y, N::X]; sort($p); $n = 0; for ($i = 1; $i < 5; $i++) { $n += $p[$i] === $p[$i - 1] ? 0 : 1; } echo $n, "\n";' : '';
eval($c);
"#;
    assert_eq!(compile_and_run(source), concat!(
        "0=3 1=\"a\" 2=N \n",
        "0=N 1=\"a\" 2=3 \n",
        "1=3 2=\"a\" 0=N \n",
        "0=N 2=\"a\" 1=3 \n",
        "0=null 1=3 2=\"a\" 3=EE \n",
        "0=EE 1=\"a\" 2=3 3=null \n",
        "3=null 1=3 2=\"a\" 0=EE \n",
        "0=EE 2=\"a\" 1=3 3=null \n",
        "0=1 1=3 2=\"a\" 3=true 4=N \n",
        "0=N 1=\"a\" 2=3 3=1 4=true \n",
        "3=1 0=3 2=\"a\" 4=true 1=N \n",
        "1=N 2=\"a\" 0=3 3=1 4=true \n",
        "0=0 1=[1] 2=EE \n",
        "0=EE 1=[1] 2=0 \n",
        "2=0 0=[1] 1=EE \n",
        "1=EE 0=[1] 2=0 \n",
        "0=null 1=false 2=4 3=EE \n",
        "0=EE 1=4 2=null 3=false \n",
        "0=null 2=false 3=4 1=EE \n",
        "1=EE 3=4 0=null 2=false \n",
        "1\n",
    ));
}

/// A boolean comparator reports one deprecation per sort and still sorts, by asking again with
/// the operands swapped.
#[test]
fn test_eval_user_sort_accepts_a_boolean_comparator() {
    let source = r#"<?php
$c = $argc > 0 ? '$b = []; for ($i = 0; $i < 40; $i++) { $b[] = ($i * 17) % 40; } usort($b, function($x, $y) { return $x > $y; }); echo json_encode($b === range(0, 39)), "\n";' : '';
eval($c);
"#;
    let out = compile_and_run_with_heap_debug(source);
    let deprecation = "Deprecated: usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero";
    assert_eq!(out.stderr.matches(deprecation).count(), 1, "{}", out.stderr);
    assert_eq!(out.stdout, "true\n");
}

/// A sort whose comparison throws still stores the array PHP would leave behind, without
/// running `__toString()` or the comparator again, and then lets the exception through.
#[test]
fn test_eval_sort_keeps_the_partial_order_after_a_throw() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class S { public static int $n = 0; public function __construct(public string $s) {} public function __toString(): string { self::$n = self::$n + 1; if (self::$n == 3) throw new Exception("boom"); return $this->s; } }
function run($f) { S::$n = 0; $a = ["c" => new S("c"), 0 => "a", 1 => new S("d"), 2 => "b", 3 => new S("e"), 4 => "f", 5 => new S("a1")]; try { $f($a); } catch (Exception $e) { echo $e->getMessage(), " "; } foreach ($a as $k => $x) echo "$k:", $x instanceof S ? "O".$x->s : $x, " "; echo "\n"; }
foreach (["sort", "rsort", "asort", "arsort", "natsort", "natcasesort"] as $f) run($f);
$u = [5, 3, 9, 1, 7, 2]; $i = 0;
try { usort($u, function($a, $b) use (&$i) { $i = $i + 1; if ($i == 3) throw new Exception("u"); return $a <=> $b; }); } catch (Exception $e) { echo $e->getMessage(), " "; }
echo implode(",", $u), " $i\n";
$i = 0;
try { call_user_func_array("usort", [&$u, function($a, $b) use (&$i) { throw new Exception("v"); }]); } catch (Exception $e) { echo $e->getMessage(), " "; }
echo implode(",", $u), "\n";
P : '';
eval($code);
"#;
    assert_eq!(compile_and_run(source), concat!(
        "boom 0:a 1:b 2:f 3:Oa1 4:Oc 5:Od 6:Oe \n",
        "boom 0:Oe 1:Od 2:Oc 3:Oa1 4:f 5:b 6:a \n",
        "boom 0:a 2:b 4:f 5:Oa1 c:Oc 1:Od 3:Oe \n",
        "boom 3:Oe 1:Od c:Oc 5:Oa1 4:f 2:b 0:a \n",
        "boom 1:Od 0:a c:Oc 3:Oe 5:Oa1 2:b 4:f \n",
        "boom 1:Od 0:a c:Oc 3:Oe 5:Oa1 2:b 4:f \n",
        "u 3,5,9,1,7,2 3\n",
        "v 3,5,9,1,7,2\n",
    ));
}

/// After a throw, comparisons of the arrays left to sort run no further `__toString()`, at any
/// depth, and order the elements as PHP does.
#[test]
fn test_eval_sort_runs_no_nested_conversion_after_a_throw() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class T { public function __toString(): string { echo "call "; throw new RuntimeException("no"); } }
function run($f) { $a = [[2], [new T], ["x"], [1], new T, "y"]; try { $f($a); } catch (RuntimeException $e) { echo "caught "; } foreach ($a as $k => $v) echo "$k:", json_encode($v instanceof T ? "T" : (is_array($v) && $v[0] instanceof T ? ["T"] : $v)), " "; echo "\n"; }
foreach (["sort", "rsort", "asort", "arsort"] as $f) run($f);
P : '';
eval($code);
"#;
    let out = compile_and_run(source);
    let lines: Vec<&str> = out.lines().filter(|line| line.starts_with("call ")).collect();
    assert_eq!(lines, [
        r#"call caught 0:"y" 1:["T"] 2:[1] 3:[2] 4:["x"] 5:"T" "#,
        r#"call caught 0:"T" 1:[2] 2:["T"] 3:["x"] 4:[1] 5:"y" "#,
        r#"call caught 5:"y" 1:["T"] 3:[1] 0:[2] 2:["x"] 4:"T" "#,
        r#"call caught 4:"T" 0:[2] 1:["T"] 2:["x"] 3:[1] 5:"y" "#,
    ]);
}

/// Comparisons that keep failing after the first throw, as recursive objects do, leave the
/// first exception in place, and `sort()` still stores the renumbered array.
#[test]
fn test_eval_sort_finishes_when_later_comparisons_throw_too() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class N { public $self; public function __construct(public string $n) { $this->self = $this; } }
foreach (["sort", "rsort", "asort", "arsort"] as $f) {
    $a = ["x" => new N("x"), "y" => new N("y"), "z" => new N("z")];
    try { $f($a); } catch (Error $e) { echo $e->getMessage(), "|", $e->getPrevious() === null ? "single" : "chained", "|"; }
    foreach ($a as $k => $v) echo $k, ":", $v->n, " ";
    echo "\n";
}
P : '';
eval($code);
"#;
    let message = "Nesting level too deep - recursive dependency?|single|";
    assert_eq!(compile_and_run(source), format!(
        "{message}0:x 1:y 2:z \n{message}0:x 1:y 2:z \n{message}x:x y:y z:z \n{message}x:x y:y z:z \n"
    ));
}

/// Once a comparison has thrown, the rest of the sort reaches no error handler, so the first
/// exception survives and the reordered array is still stored.
#[test]
fn test_eval_sort_reaches_no_error_handler_after_a_throw() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class T { public function __toString(): string { throw new RuntimeException("first"); } }
class O {}
set_error_handler(function ($level, $message) { echo "H "; throw new LogicException("handler"); });
function run($f) { $a = [new T, "a", new O, 1, "b", new O, 0]; try { $f($a); } catch (Exception $e) { echo get_class($e), " "; } foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : $v, " "; echo "\n"; }
foreach (["sort", "rsort", "asort", "arsort"] as $f) run($f);
P : '';
eval($code);
"#;
    assert_eq!(
        compile_and_run(source),
        "RuntimeException 0:0 1:a 2:O 3:T 4:1 5:b 6:O \n\
         RuntimeException 0:T 1:O 2:b 3:a 4:1 5:O 6:0 \n\
         RuntimeException 6:0 1:a 2:O 0:T 3:1 4:b 5:O \n\
         RuntimeException 0:T 2:O 4:b 1:a 3:1 5:O 6:0 \n"
    );
}

/// A `__toString()` that writes through a referenced element is seen by the comparisons that
/// follow it.
#[test]
fn test_eval_sort_compares_what_a_reference_holds_now() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class R { public function __construct(public string $s) {} public function __toString(): string { global $x; $x = "0"; return $this->s; } }
foreach (["sort", "rsort", "asort", "arsort", "natsort"] as $f) { $x = "m"; $a = [new R("c"), "d", &$x, "a", new R("b")]; $f($a); echo $f, ":"; foreach ($a as $k => $v) echo " $k=", $v instanceof R ? "R" . $v->s : $v; echo "\n"; unset($a); }
P : '';
eval($code);
"#;
    assert_eq!(
        compile_and_run(source),
        "sort: 0=0 1=a 2=Rb 3=Rc 4=d\n\
         rsort: 0=d 1=Rc 2=Rb 3=a 4=0\n\
         asort: 2=0 3=a 4=Rb 0=Rc 1=d\n\
         arsort: 1=d 0=Rc 4=Rb 3=a 2=0\n\
         natsort: 2=0 3=a 4=Rb 0=Rc 1=d\n"
    );
}

/// An error handler that throws on a warning raised inside `eval()` is caught by the fragment's
/// own `catch`, for the sort diagnostics and for any other interpreter warning.
#[test]
fn test_eval_catches_what_an_error_handler_throws() {
    let source = r#"<?php
set_error_handler(function (int $level, string $message) { throw new RuntimeException($message); });
$code = $argc > 0 ? <<<'P'
function attempt(callable $f) { try { $f(); echo "no\n"; } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; } }
attempt(function () { $a = [2, 1, 3]; usort($a, function ($x, $y) { return $x > $y; }); });
attempt(function () { $b = [[1], "b", "a"]; natsort($b); });
attempt(function () { $b = [[1], "b", "a"]; natcasesort($b); });
attempt(function () { sprintf("%s", []); });
P : '';
eval($code);
"#;
    assert_eq!(
        compile_and_run(source),
        "usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero\n\
         Array to string conversion\n\
         Array to string conversion\n\
         Array to string conversion\n"
    );
}

/// Every flag orders string and integer arrays inside `eval()`.
#[test]
fn test_eval_value_sorts_apply_every_flag() {
    let source = r#"<?php
eval(<<<'CODE'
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
CODE);
"#;
    assert_eq!(compile_and_run(source), r#"0 [["Orange","Orange1","Orange3","banana","lemon","orange","orange2","orange20"],["orange20","orange2","orange","lemon","banana","Orange3","Orange1","Orange"],{"O":"Orange","O1":"Orange1","O3":"Orange3","b":"banana","l":"lemon","o":"orange","o2":"orange2","o20":"orange20"},{"o20":"orange20","o2":"orange2","o":"orange","l":"lemon","b":"banana","O3":"Orange3","O1":"Orange1","O":"Orange"}]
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

/// A conversion that throws inside `eval()` keeps every element.
#[test]
fn test_eval_value_sort_flags_survive_a_throwing_conversion() {
    let source = r#"<?php
eval(<<<'CODE'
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
CODE);
"#;
    assert_eq!(compile_and_run(source), r#"boom3 boom2 a,b9,b10,c,
boom3 boom2 a,b9,b10,c,
boom3 boom2 a,b9,b10,c,
Object of class stdClass could not be converted to string
 0.5 object 2
"#);
}

/// When the right operand's `__toString()` throws, a flagged sort still compares the string the
/// left one already gave, as PHP does, so both directions order the pair like PHP.
#[test]
fn test_eval_flagged_sorts_keep_the_left_conversion_after_a_throw() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class Good { public function __toString(): string { echo "good;"; return 'a'; } }
class Bad { public function __toString(): string { echo "bad;"; throw new Exception('x'); } }
foreach ([SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_LOCALE_STRING, SORT_NATURAL] as $flags) {
    foreach (['sort', 'rsort'] as $f) {
        $a = [new Good, new Bad];
        try { $f($a, $flags); } catch (Exception $e) { echo $e->getMessage(), ';'; }
        echo get_class($a[0]), "\n";
    }
}
P : '';
eval($code);
"#;
    assert_eq!(compile_and_run(source), "good;bad;x;Bad\ngood;bad;x;Good\n".repeat(4));
}

/// Only the retry of the comparison that threw reuses the left operand's string.
#[test]
fn test_eval_sorts_reuse_a_left_string_only_for_the_throwing_comparison() {
    let source = r#"<?php
$code = $argc > 0 ? <<<'P'
class Good { public function __toString(): string { return "a"; } }
class Bad { public function __toString(): string { throw new Exception("boom"); } }
foreach ([SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_NATURAL, SORT_LOCALE_STRING] as $f) {
  foreach (["sort", "rsort", "asort", "arsort"] as $fn) {
    $a = [new Good, new Bad, "0", "b", "1", "c"];
    try { $fn($a, $f); } catch (Exception $e) { echo $e->getMessage(), " "; }
    foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : $v, " ";
    echo "\n";
  }
}
foreach (["natsort", "natcasesort"] as $fn) {
  $a = [new Good, new Bad, "0", "b", "1", "c"];
  try { $fn($a); } catch (Exception $e) { echo $e->getMessage(), " "; }
  foreach ($a as $k => $v) echo $k, ":", is_object($v) ? get_class($v) : $v, " ";
  echo "\n";
}
P : '';
eval($code);
"#;
    assert_eq!(compile_and_run(source), concat!(
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 0:Bad 1:Good 2:0 3:1 4:b 5:c \n",
        "boom 0:c 1:b 2:1 3:0 4:Good 5:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 5:c 3:b 4:1 2:0 0:Good 1:Bad \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
        "boom 1:Bad 0:Good 2:0 4:1 3:b 5:c \n",
    ));
}
