//! Purpose:
//! Regression tests for PHP references that involve a program global, meaning a top-level
//! variable that some function reaches through `global`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The value of such a variable lives in a symbol, not in the frame slot of its name. Every
//!   form of reference has to join the symbol, whichever side of the reference the global is on.
//! - Each case also requires balanced heap ownership.
//! - `seed()` hides a value's type where a case gives the variable values of several types.

use crate::support::*;

/// Runs a fixture with heap checks and requires PHP's output and a clean leak summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `$x = &$k` shares the global in both directions, and copies taken before it stay separate.
#[test]
fn test_program_global_reference_assignment() {
    assert_clean(r#"<?php
function show() { global $k; echo json_encode($k), '|'; }
$k = [1, "b"];
$copy = $k;
$x = &$k;
$x[] = 3;
show();
$k = [9];
echo json_encode($x), json_encode($copy), '|';
unset($k);
$x[] = 5;
echo isset($k) ? "set" : "unset", json_encode($x), '|';
show();
"#, r#"[1,"b",3]|[9][1,"b"]|unset[9,5]|null|"#);
}

/// Rebinding an alias leaves the global alone, on every path through a branch.
#[test]
fn test_program_global_reference_rebinding() {
    assert_clean(r#"<?php
function show() { global $k; echo json_encode($k), '|'; }
$k = 1;
$j = 2;
$x = &$k;
$x = &$j;
$x = 7;
show();
echo $j, '|';
if ($argc > 5) { $y = &$k; } else { $y = &$j; }
$y = 8;
show();
echo $j, '|';
if ($argc > 0) { $z = &$k; } else { $z = &$j; }
$z = 9;
show();
echo $j;
"#, "1|7|1|8|9|8");
}

/// A by-reference loop writes the elements of the global itself, also when the body grows it.
#[test]
fn test_program_global_by_reference_foreach() {
    assert_clean(r#"<?php
function seed(mixed $value): mixed { return $value; }
function show() { global $k; echo json_encode($k), '|'; }
function loopInside() { global $k; foreach ($k as &$v) { $v .= "!"; } }
$k = seed([1, "b"]);
$copy = $k;
foreach ($k as &$v) { $v = "x"; show(); }
unset($v);
echo json_encode($copy), '|';
$k = ["a" => 1, "b" => "z"];
foreach ($k as $name => &$v) { $v = $name . $v; }
unset($v);
show();
loopInside();
show();
$k = [1, 2, 3];
foreach ($k as &$v) { if ($v === 1) { $k[] = 5; } if ($v === 3) { break; } $v *= 10; }
unset($v);
show();
$k = ["in" => ["deep" => [1, 2]]];
foreach ($k["in"]["deep"] as &$v) { $v++; }
unset($v);
show();
"#, concat!(
        r#"["x","b"]|["x","x"]|[1,"b"]|{"a":"a1","b":"bz"}|{"a":"a1!","b":"bz!"}|"#,
        r#"[10,20,3,5]|{"in":{"deep":[2,3]}}|"#,
    ));
}

/// A global on the target side joins the source: a local, a global, an element, a loop value.
#[test]
fn test_program_global_as_reference_target() {
    assert_clean(r#"<?php
function seed(mixed $value): mixed { return $value; }
class Box { public $slot = 3; }
function show() { global $k; echo json_encode($k), '|'; }
function showOther() { global $other; echo json_encode($other), '|'; }
$local = 1;
$k = seed(0);
$k = &$local;
$k = 5;
echo $local, '|';
$local = 6;
show();
$other = "o";
$k = &$other;
$k = "p";
showOther();
echo $local, '|';
$items = ["q" => 1, "r" => "s"];
$k = &$items["q"];
$k++;
echo json_encode($items), '|';
$box = new Box();
$k = &$box->slot;
$k = "in";
echo $box->slot, '|';
$rows = [1, "w"];
foreach ($rows as &$k) { $k = "m"; show(); }
unset($k);
echo json_encode($rows), '|';
show();
"#, r#"5|6|"p"|6|{"q":2,"r":"s"}|in|"m"|"m"|["m","m"]|null|"#);
}

/// `global $k; $k = &$other;` rebinds the function's own name and leaves the global unchanged.
#[test]
fn test_program_global_rebound_inside_a_function() {
    assert_clean(r#"<?php
function rebind() {
    for ($i = 0; $i < 3; $i++) {
        global $k;
        $k .= "a";
        $k = &$other;
        $other = $i;
    }
    echo $k, $other, '|';
}
function loopValue(array $rows) {
    global $k;
    foreach ($rows as &$k) { $k = "r"; }
    unset($k);
    return $rows;
}
$k = "s";
rebind();
echo $k, '|', json_encode(loopValue([1, 2])), $k;
"#, r#"22|saaa|["r","r"]saaa"#);
}

/// Closures capture the global by reference, including a closure that calls itself.
#[test]
fn test_program_global_captured_by_reference() {
    assert_clean(r#"<?php
function show() { global $k; echo json_encode($k), '|'; }
function callFactorial() { global $factorial; return $factorial(4); }
$k = 0;
$count = function () use (&$k) { $k++; return $k; };
echo $count(), $count(), '|';
show();
$k = 10;
echo $count(), '|';
unset($k);
$count();
echo isset($k) ? "set" : "unset", '|';
$factorial = function ($n) use (&$factorial) { return $n < 2 ? 1 : $n * $factorial($n - 1); };
echo $factorial(5), callFactorial();
unset($factorial);
"#, "12|2|11|unset|12024");
}

/// A `mixed` by-reference parameter of a function, method, constructor or closure writes back.
#[test]
fn test_program_global_mixed_reference_arguments() {
    assert_clean(r#"<?php
class Writer {
    function __construct(mixed &$slot) { $slot = "made"; }
    function set(&$slot) { $slot = [1, "n"]; }
    static function clear(mixed &$slot) { $slot = null; }
}
function show() { global $k; echo json_encode($k), '|'; }
function write(int $value, mixed &$slot) { $slot = $value; show(); }
function swap(mixed &$left, mixed &$right) { $held = $left; $left = $right; $right = $held; }
function fail(mixed &$slot) { $slot = "partial"; throw new Exception("stop"); }
$k = $argc ? 1 : "q";
write(slot: $k, value: 7);
$writer = new Writer($k);
show();
$writer->set($k);
show();
Writer::clear($k);
show();
$close = function (mixed &$slot) { $slot = "closed"; };
$close($k);
show();
$second = "two";
swap($k, $second);
show();
echo $second, '|';
try { fail($k); } catch (Exception $error) { echo $error->getMessage(), '|'; }
unset($error);
show();
"#, r#"7|"made"|[1,"n"]|null|"closed"|"two"|closed|stop|"partial"|"#);
}

/// Array elements, instance properties and static properties bind to the global's storage.
#[test]
fn test_program_global_bound_into_containers() {
    assert_clean(r#"<?php
function seed(mixed $value): mixed { return $value; }
class Holder {
    public $slot;
    public static $shared;
    private $list = [];
    function collect() { global $k; $this->list = &$k; $this->list[] = "end"; }
}
function show() { global $k; echo json_encode($k), '|'; }
$k = seed(1);
$items = [];
$items["z"] = &$k;
$items["z"] = 5;
show();
$k = 6;
echo $items["z"], '|';
$holder = new Holder();
$holder->slot = &$k;
$holder->slot = 7;
show();
echo $items["z"], '|';
Holder::$shared = &$k;
Holder::$shared = 8;
show();
$k = ["start"];
$holder->collect();
show();
echo json_encode(Holder::$shared);
Holder::$shared = null;
"#, r#"5|6|7|7|8|["start","end"]|["start","end"]"#);
}

/// Destructors run when the last member of the reference set goes away, not at an earlier rebind.
#[test]
fn test_program_global_reference_destructor_order() {
    assert_clean(r#"<?php
function seed(mixed $value): mixed { return $value; }
class Noisy { function __destruct() { echo "~"; } }
function show() { global $k; echo json_encode($k), '|'; }
$k = seed(new Noisy());
$j = seed(1);
$x = &$k;
unset($k);
echo "kept|";
$x = &$j;
echo "|";
$k = new Noisy();
$k = &$j;
echo "|";
$k = 2;
echo $x, '|';
unset($k);
$k = [new Noisy(), new Noisy()];
foreach ($k as &$v) {}
unset($v);
echo "loop|";
unset($k);
echo "|";
show();
"#, "kept|~|~|2|loop|~~|null|");
}

/// Built-in functions that change an array in place reach a global that is part of a reference.
#[test]
fn test_program_global_reference_in_place_builtins() {
    assert_clean(r#"<?php
function show() { global $k; echo json_encode($k), '|'; }
function inside() { global $k; array_push($k, 6); echo array_shift($k), '|'; }
$k = [3, "c", 2];
$x = &$k;
sort($k);
array_push($k, 9, 8);
array_unshift($k, 7);
show();
echo array_pop($k), array_shift($k), '|';
array_splice($k, 1, 1, ["z", "y"]);
echo json_encode($x), '|';
$copy = $k;
usort($k, function ($a, $b) { return strcmp((string) $a, (string) $b); });
echo json_encode($x), json_encode($copy), '|';
inside();
array_walk($k, function (&$v, $i) { $v = $i . $v; });
echo json_encode($x);
"#, r#"[7,2,3,"c",9,8]|87|[2,"z","y","c",9]|[2,9,"c","y","z"][2,"z","y","c",9]|2|["09","1c","2y","3z","46"]"#);
    assert_clean(r#"<?php
function inside() { global $k; ksort($k); array_push($k, "tail"); }
$k = ["b" => 1, "a" => "z"];
$x = &$k;
inside();
echo json_encode($x), array_pop($k), json_encode($x);
"#, r#"{"a":"z","b":1,"0":"tail"}tail{"a":"z","b":1}"#);
}

/// An `array` or nullable by-reference parameter of any callable writes back to the global.
#[test]
fn test_program_global_array_reference_arguments() {
    assert_clean(r#"<?php
class Writer {
    function add(array &$rows) { $rows["m"] = 1; }
    static function push(array &$rows) { $rows[] = "s"; }
}
function show() { global $k; echo json_encode($k), '|'; }
function add(array &$rows) { $rows["f"] = "x"; }
function append(array &$rows) { $rows[] = 5; }
function inside() { global $k; append($k); }
$k = [1, "b"];
append($k);
show();
inside();
show();
add(rows: $k);
$writer = new Writer();
$writer->add($k);
Writer::push($k);
show();
$close = function (array &$rows) { $rows = ["new", 2]; };
$close($k);
show();
"#, concat!(
        r#"[1,"b",5]|[1,"b",5,5]|{"0":1,"1":"b","2":5,"3":5,"f":"x","m":1,"4":"s"}|"#,
        r#"["new",2]|"#,
    ));
}
