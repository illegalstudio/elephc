//! Purpose:
//! End-to-end tests for what `usort()`, `uasort()` and `uksort()` hand their comparator, and for
//! comparators that answer with a `bool`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness, via `arrays/mod.rs`.
//!
//! Key details:
//! - Expected output is PHP 8.5's. The test runner strips diagnostics from stdout, so a fixture
//!   that counts them prints each one from its own error handler.
//! - The key, method and `bool` fixtures also run under `--heap-debug` and must leave no live
//!   block, throwing comparators included. The others only compare output: error handlers that
//!   run during a sort, and `array_pad()` over mixed values, leave blocks live on their own.

use crate::support::*;

/// Runs a fixture plainly and under heap debug, which must report a clean heap.
fn assert_sorts(source: &str, expected: &str) {
    assert_eq!(compile_and_run(source), expected);
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// String keys, and keys whose kind is only known at run time, reach the comparator as themselves,
/// and `array_keys()` before a key sort reports them as themselves too.
#[test]
fn test_uksort_hands_over_string_and_runtime_keys() {
    assert_sorts(SORT_KEYS, SORT_KEYS_PHP);
}

/// Fixture for [`test_uksort_hands_over_string_and_runtime_keys`].
const SORT_KEYS: &str = r#"<?php
// Keys written through variables: the hash is typed int-keyed until a string key arrives.
$h = [];
foreach (['b', 5, 'a', 2] as $i => $k) { $h[$k] = $i; }
uksort($h, fn($x, $y) => strcmp((string) $x, (string) $y));
var_dump($h);
// Statically string keys.
$s = ['beta' => 1, 'alpha' => 2, 'gamma' => 3];
uksort($s, function ($x, $y) { return strcmp($x, $y); });
echo json_encode($s), "\n";
uksort($s, fn(string $x, string $y): int => $y <=> $x);
echo json_encode($s), "\n";
$len = 'strlen';
uksort($s, fn($x, $y) => $len($x) - $len($y));
echo implode(',', array_keys($s)), "\n";
// Keys read before a key sort keep their kind too.
$m = [];
foreach (['x', 7, 'y'] as $k) { $m[$k] = "v$k"; }
$keys = array_keys($m);
ksort($m);
var_dump($keys);
try {
    uksort($s, function ($x, $y) { throw new Exception("stop at " . gettype($x)); });
} catch (Exception $e) {
    echo $e->getMessage(), " ", count($s), "\n";
}
"#;

/// PHP 8.5 output for [`SORT_KEYS`].
const SORT_KEYS_PHP: &str = r#"array(4) {
  [2]=>
  int(3)
  [5]=>
  int(1)
  ["a"]=>
  int(2)
  ["b"]=>
  int(0)
}
{"alpha":2,"beta":1,"gamma":3}
{"gamma":3,"beta":1,"alpha":2}
beta,gamma,alpha
array(3) {
  [0]=>
  string(1) "x"
  [1]=>
  int(7)
  [2]=>
  string(1) "y"
}
stop at string 3
"#;

/// `[$object, 'method']`, `['Class', 'method']` and first-class methods compare boxed operands,
/// converted to the parameter types the method declares.
#[test]
fn test_method_comparators_over_mixed_values() {
    assert_sorts(METHOD_COMPARATORS, METHOD_COMPARATORS_PHP);
}

/// Fixture for [`test_method_comparators_over_mixed_values`].
const METHOD_COMPARATORS: &str = r#"<?php
class Order {
    public function __construct(private int $sign) {}
    public function cmp($a, $b) { return $this->sign * strcmp((string) $a, (string) $b); }
    public function typed(string $a, string $b): int { return $this->sign * strcmp($a, $b); }
    public function ints(int $a, int $b): int { return $this->sign * ($a <=> $b); }
    public static function reverse($a, $b) { return strcmp((string) $b, (string) $a); }
    public function refuse($a, $b) { throw new RuntimeException("refused"); }
}
$o = new Order(1);
$a = [3, 'x', 1];
usort($a, [$o, 'cmp']);
echo json_encode($a), "\n";
usort($a, [new Order(-1), 'cmp']);
echo json_encode($a), "\n";
usort($a, $o->cmp(...));
echo json_encode($a), "\n";
usort($a, ['Order', 'reverse']);
echo json_encode($a), "\n";
usort($a, 'Order::reverse');
echo json_encode($a), "\n";
$h = ['q' => 3, 4 => 'x', 'b' => 1];
uasort($h, [$o, 'typed']);
echo json_encode($h), "\n";
uksort($h, [$o, 'cmp']);
echo json_encode($h), "\n";
uksort($h, Order::reverse(...));
echo json_encode($h), "\n";
$n = [3, 1, 2];
usort($n, [$o, 'ints']);
echo json_encode($n), "\n";
for ($i = 0; $i < 3; $i++) {
    try {
        usort($a, [new Order($i), 'refuse']);
    } catch (RuntimeException $e) {
        echo $e->getMessage(), $i, "\n";
    }
}
"#;

/// PHP 8.5 output for [`METHOD_COMPARATORS`].
const METHOD_COMPARATORS_PHP: &str = r#"[1,3,"x"]
["x",3,1]
[1,3,"x"]
["x",3,1]
["x",3,1]
{"b":1,"q":3,"4":"x"}
{"4":"x","b":1,"q":3}
{"q":3,"b":1,"4":"x"}
[1,2,3]
refused0
refused1
refused2
"#;

/// A comparator returning `bool` sorts correctly, and each sort reports it once.
#[test]
fn test_bool_comparators_sort_and_are_deprecated_once_per_sort() {
    assert_sorts(BOOL_COMPARATORS, BOOL_COMPARATORS_PHP);
}

/// Fixture for [`test_bool_comparators_sort_and_are_deprecated_once_per_sort`].
const BOOL_COMPARATORS: &str = r#"<?php
set_error_handler(function ($level, $message) { echo "[", $level, " ", $message, "]\n"; return true; });
$a = [3, 1, 2];
usort($a, function ($x, $y) { return $x > $y; });
echo json_encode($a), "\n";
$d = ['c' => 3, 'a' => 1, 'b' => 2];
uasort($d, fn(int $x, int $y): bool => $x > $y);
echo json_encode($d), "\n";
uksort($d, fn($x, $y) => $x < $y);
echo json_encode($d), "\n";
$s = ['pear', 'fig', 'apple'];
usort($s, fn($x, $y) => $x > $y);
echo json_encode($s), "\n";
$m = [2, '10', 1.5];
usort($m, fn($x, $y) => $x > $y);
echo json_encode($m), "\n";
// The answer's own type decides, call by call; only the first bool of a sort is reported.
$calls = 0;
$k = [5, 4, 3, 2];
usort($k, function ($x, $y) use (&$calls) { $calls++; return $calls % 2 ? $x > $y : $x <=> $y; });
echo json_encode($k), "\n";
// Integers, floats, null and numeric strings are not reported.
$q = [2, 1];
usort($q, fn($x, $y) => $x - $y);
usort($q, function ($x, $y) { return null; });
echo json_encode($q), "\n";
// Equal elements stay in order.
$t = ['b1', 'a1', 'b2', 'a2'];
usort($t, fn($x, $y) => $x[0] > $y[0]);
echo json_encode($t), "\n";
restore_error_handler();
// A nested sort is a sort of its own. How often the outer one reports depends on how many
// comparisons it makes, so the reports are silenced.
$n = [2, 1];
@usort($n, function ($x, $y) {
    $inner = [4, 3];
    usort($inner, fn($p, $q) => $p > $q);
    return $x > $y;
});
echo json_encode($n), "\n";
"#;

/// PHP 8.5 output for [`BOOL_COMPARATORS`].
const BOOL_COMPARATORS_PHP: &str = r#"[8192 usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
[1,2,3]
[8192 uasort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
{"a":1,"b":2,"c":3}
[8192 uksort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
{"c":3,"b":2,"a":1}
[8192 usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
["apple","fig","pear"]
[8192 usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
[1.5,2,"10"]
[8192 usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
[2,3,4,5]
[1,2]
[8192 usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero]
["a1","a2","b1","b2"]
[1,2]
"#;

/// An error handler that throws on the deprecation stops the sort, and the `try` around it
/// catches the exception, at the top level and in a function.
///
/// Heap balance is not asserted: an exception a handler throws during any sort leaves blocks
/// live, whatever raised the diagnostic.
#[test]
fn test_bool_comparator_deprecation_can_be_thrown_and_caught() {
    assert_eq!(compile_and_run(BOOL_COMPARATOR_HANDLER), BOOL_COMPARATOR_HANDLER_PHP);
}

/// Fixture for [`test_bool_comparator_deprecation_can_be_thrown_and_caught`].
const BOOL_COMPARATOR_HANDLER: &str = r#"<?php
$t = ['b1', 'a1', 'b2', 'a2'];
set_error_handler(function ($no, $message) { throw new ErrorException($message); });
try {
    usort($t, fn($x, $y) => $x < $y);
} catch (ErrorException $e) {
    echo $e->getMessage(), "\n";
}
echo count($t), "\n";
function sorted_or_not(array $list) {
    try { usort($list, fn($x, $y) => $x < $y); } catch (ErrorException $e) { return "stopped"; }
    return "sorted";
}
echo sorted_or_not([1, 2]), "\n";
"#;

/// PHP 8.5 output for [`BOOL_COMPARATOR_HANDLER`].
const BOOL_COMPARATOR_HANDLER_PHP: &str = r#"usort(): Returning bool from comparison function is deprecated, return an integer less than, equal to, or greater than zero
4
stopped
"#;

/// Lists filled under `foreach` keys, sorted, then read by key.
const RELABELLED_LISTS: &str = r#"<?php
// A list filled under foreach keys may hold string keys; a sort must not hide or invent them.
function relabelled(array $source, $pad) {
    $h = []; foreach ($source as $k => $v) { if ($v > 1) $h[$k] = $v; }
    asort($h);
    array_walk($h, function ($v, $k) { echo $k, '=', $v, ' '; });
    echo json_encode(array_flip(array_keys($h))), json_encode(array_pad($h, 5, $pad)), "\n";
}
relabelled([9, 3, 1, 5], 7);
function relabelled_keys(array $source) {
    $h = []; foreach ($source as $k => $v) $h[$k] = $v;
    asort($h); $copy = $h;
    echo implode(',', array_keys($h)), ' ', implode(',', array_keys($copy)), "\n";
}
relabelled_keys(['x' => 3, 'y' => 1, 5 => 2]);
relabelled_keys([4, 3]);
$source = ['x' => 3, 'y' => 1];
$h = []; foreach ($source as $k => $v) $h[$k] = $v;
echo count($h);
$h = [3, 1, 2]; asort($h);
echo json_encode(array_unique(array_keys($h))), "\n";
"#;

/// PHP 8.5's output for [`RELABELLED_LISTS`].
const RELABELLED_LISTS_PHP: &str = r#"1=3 3=5 0=9 {"1":0,"3":1,"0":2}[3,5,9,7,7]
y,5,x y,5,x
1,0 1,0
2[1,2,0]
"#;

/// A list that may hold string keys keeps every key through a value sort, still works with the
/// key-reading builtins, and loses that status when the variable is assigned a new list.
#[test]
fn test_lists_filled_under_foreach_keys_keep_their_keys_after_a_sort() {
    assert_eq!(compile_and_run(RELABELLED_LISTS), RELABELLED_LISTS_PHP);
}

/// A `bool` comparator whose deprecation handler sorts as well.
const SORTING_HANDLER: &str = r#"<?php
// The error handler sorts too: the outer sort still reports its bool comparator once.
set_error_handler(function ($level, $message) {
    $inner = [2, 1]; usort($inner, fn($a, $b) => $a - $b);
    echo "reported ", json_encode($inner), "\n"; return true;
});
$list = [5, 4, 3, 2, 1, 6, 7]; usort($list, fn($a, $b) => $a > $b);
echo json_encode($list), "\n";
"#;

/// PHP 8.5's output for [`SORTING_HANDLER`].
const SORTING_HANDLER_PHP: &str = r#"reported [1,2]
[1,2,3,4,5,6,7]
"#;

/// A sort inside the error handler does not make the outer sort report again.
#[test]
fn test_bool_comparator_is_reported_once_when_the_handler_sorts() {
    assert_eq!(compile_and_run(SORTING_HANDLER), SORTING_HANDLER_PHP);
}
