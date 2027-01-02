//! Purpose:
//! Interpreter tests for array aggregation, mapping, mutation, and sorting builtins.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - These cases cover array builtins that transform or reorder array values.

use super::super::*;
use super::support::*;

/// A single push may fill the final two integer keys before a further value is rejected.
#[test]
fn execute_program_array_max_key_push_fills_last_two_keys() {
    let program = parse_fragment(br#"
$source = [PHP_INT_MAX - 2 => 1];
$a = $source;
echo array_push($a, 2, 3), ":", $a[PHP_INT_MAX - 1], ":", $a[PHP_INT_MAX], ":", count($source), ":";
$b = [PHP_INT_MAX - 2 => 1];
$push = "array_push";
echo $push($b, 2, 3), ":", $b[PHP_INT_MAX], ":";
$c = [PHP_INT_MAX - 2 => 1];
try { array_push($c, 2, 3, 4); }
catch (Error $error) { echo $error->getMessage(), ":"; }
echo count($c), ":", $c[PHP_INT_MAX - 1], ":", $c[PHP_INT_MAX];
"#).expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    assert_eq!(values.output, "3:2:3:1:3:3:Cannot add element to the array as the next element is already occupied:3:2:3");
    assert_eq!(values.get(result), FakeValue::Null);
}

/// Verifies eval `ord()` returns the first byte and supports callable dispatch.
#[test]
fn execute_program_dispatches_ord_builtin() {
    let program = parse_fragment(
        br#"echo ord("A");
echo ":" . ord("");
echo ":" . call_user_func("ord", "B");
echo ":" . call_user_func_array("ord", ["C"]);
echo ":"; echo function_exists("ord");
return ord("Z");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "65:0:66:67:1");
    assert_eq!(values.get(result), FakeValue::Int(90));
}
/// Verifies eval array aggregate builtins iterate array values and support callable dispatch.
#[test]
fn execute_program_dispatches_array_aggregate_builtins() {
    let program = parse_fragment(
        br#"echo array_sum([1, 2, 3]);
echo ":" . array_product([2, 3, 4]);
echo ":" . array_sum([]);
echo ":" . array_product([]);
echo ":" . array_sum(["a" => 2, "b" => 5]);
echo ":" . call_user_func("array_sum", [3, 4]);
echo ":" . call_user_func_array("array_product", [[2, 5]]);
echo ":"; echo function_exists("array_sum");
return function_exists("array_product");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "6:24:0:1:7:7:10:1");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `array_map()` applies callbacks and preserves source keys.
#[test]
fn execute_program_dispatches_array_map_builtin() {
    let program = parse_fragment(
        br#"function eval_map_double($value) { return $value * 2; }
$mapped = array_map("eval_map_double", [1, 2, 3]);
echo $mapped[0] . ":" . $mapped[2] . ":";
$assoc = array_map("strtoupper", ["a" => "x", "b" => "y"]);
echo $assoc["a"] . ":" . $assoc["b"] . ":";
$identity = array_map(null, ["k" => "v"]);
echo $identity["k"] . ":";
function eval_map_pair($left, $right) { return $left . "-" . ($right ?? "N"); }
$pairs = array_map("eval_map_pair", ["a" => "L", "b" => "R"], ["x" => "1"]);
echo $pairs[0] . ":" . $pairs[1] . ":";
$zipped = array_map(null, [1, 2], [3, 4]);
echo $zipped[0][0] . $zipped[0][1] . ":" . $zipped[1][0] . $zipped[1][1] . ":";
$call = call_user_func("array_map", "intval", ["7"]);
echo $call[0] . ":";
$multi_call = call_user_func("array_map", "eval_map_pair", ["Q"], ["9"]);
echo $multi_call[0] . ":";
$spread = call_user_func_array("array_map", ["callback" => "strval", "array" => [8]]);
echo $spread[0] . ":";
return function_exists("array_map");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "2:6:X:Y:v:L-1:R-N:13:24:7:Q-9:8:");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies an internal function's callback binds arguments in PHP's engine-frame coercive
/// mode even when the eval fragment declared strict types.
#[test]
fn execute_program_internal_callback_binding_stays_weak_under_strict_eval() {
    let program = parse_fragment(
        br#"declare(strict_types=1);
$mapped = array_map(function (int $value): int { return $value; }, ["7"]);
return $mapped[0];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(7));
}
/// Verifies eval `array_reduce()` folds values through a string callback.
#[test]
fn execute_program_dispatches_array_reduce_builtin() {
    let program = parse_fragment(
            br#"function eval_reduce_sum($carry, $item) { return $carry + $item; }
echo array_reduce([1, 2, 3], "eval_reduce_sum", 10) . ":";
function eval_reduce_join($carry, $item) { return $carry . $item; }
echo array_reduce([4, 5], "eval_reduce_sum") . ":";
echo array_reduce(["a", "b"], "eval_reduce_join", "") . ":";
$named = array_reduce(array: [6, 7], callback: "eval_reduce_sum");
echo $named . ":";
$call = call_user_func("array_reduce", [4, 5], "eval_reduce_sum");
echo $call . ":";
$spread = call_user_func_array("array_reduce", ["array" => [2, 3], "callback" => "eval_reduce_sum", "initial" => 4]);
echo $spread . ":";
return function_exists("array_reduce");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "16:9:ab:13:9:9:");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `array_walk()` invokes string callbacks with value and key cells.
#[test]
fn execute_program_dispatches_array_walk_builtin() {
    let program = parse_fragment(
            br#"function eval_walk_show($value, $key) { echo $key . "=" . $value . ";"; }
$show = ["a" => 2, "b" => 3];
echo array_walk($show, "eval_walk_show") ? "T:" : "F:";
$call = call_user_func("array_walk", [4, 5], "eval_walk_show");
$spread = call_user_func_array("array_walk", ["array" => ["z" => 6], "callback" => "eval_walk_show"]);
function eval_walk_add_key(&$value, $key) { $value = $value + $key + 1; }
$items = [10, 20];
array_walk($items, "eval_walk_add_key");
echo $items[0] . ":" . $items[1] . ":";
$aliased = [3, 4];
$alias =& $aliased;
array_walk($alias, "eval_walk_add_key");
echo $aliased[0] . ":" . $alias[1] . ":";
$original = [5, 6];
$copy = $original;
array_walk($copy, "eval_walk_add_key");
echo $original[0] . ":" . $original[1] . ":" . $copy[0] . ":" . $copy[1] . ":";
class EvalArrayWalkByRefCallbackBox {
    public function tag(&$value, $key) { $value = $value . $key; }
}
$letters = ["a" => "X", "b" => "Y"];
array_walk($letters, [new EvalArrayWalkByRefCallbackBox(), "tag"]);
echo $letters["a"] . ":" . $letters["b"] . ":";
$named = [1];
array_walk(callback: "eval_walk_add_key", array: $named);
echo $named[0] . ":";
return function_exists("array_walk");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "a=2;b=3;T:0=4;1=5;z=6;11:22:4:6:5:6:6:8:Xa:Yb:2:"
    );
    assert_eq!(
        values.warnings,
        vec![
            "array_walk(): Argument #1 ($array) must be passed by reference, value given",
            "array_walk(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `array_pop()` and `array_shift()` write back writable lvalue calls.
#[test]
fn execute_program_dispatches_array_pop_shift_builtins() {
    let program = parse_fragment(
        br#"$a = [1, 2, 3];
echo array_pop($a) . ":" . count($a) . ":" . $a[1] . ":";
$b = ["x" => 1, 10 => 2, "y" => 3, 11 => 4];
echo array_shift(array: $b) . ":" . $b[0] . ":" . $b["y"] . ":" . $b[1] . ":";
$c = [4, 5];
echo call_user_func("array_pop", $c) . ":" . count($c) . ":" . $c[1] . ":";
$d = [6, 7];
echo call_user_func_array("array_shift", ["array" => $d]) . ":" . count($d) . ":" . $d[0] . ":";
class EvalArrayPopShiftPropertyBox {
    public array $items = ["p", "q"];
    public static array $staticItems = ["s", "t"];
}
$box = new EvalArrayPopShiftPropertyBox();
echo array_pop($box->items) . ":" . count($box->items) . ":" . $box->items[0] . ":";
$name = "items";
echo array_push($box->{$name}, "r") . ":" . $box->items[1] . ":";
echo array_shift(EvalArrayPopShiftPropertyBox::$staticItems) . ":" . EvalArrayPopShiftPropertyBox::$staticItems[0] . ":";
$class = "EvalArrayPopShiftPropertyBox";
$staticName = "staticItems";
echo array_unshift($class::${$staticName}, "u") . ":" . EvalArrayPopShiftPropertyBox::$staticItems[0] . ":" . EvalArrayPopShiftPropertyBox::$staticItems[1] . ":";
return function_exists("array_pop") && function_exists("array_shift");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "3:2:2:1:2:3:4:5:2:5:6:2:6:q:1:p:2:r:s:t:2:u:t:"
    );
    assert_eq!(
        values.warnings,
        vec![
            "array_pop(): Argument #1 ($array) must be passed by reference, value given",
            "array_shift(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `array_push()` and `array_unshift()` write back writable lvalue calls.
#[test]
fn execute_program_dispatches_array_push_unshift_builtins() {
    let program = parse_fragment(
        br#"$a = [1];
echo array_push($a, 2, 3) . ":" . $a[2] . ":";
$b = ["x" => 1, 10 => 2];
echo array_push($b, "A") . ":" . $b["x"] . ":" . $b[11] . ":";
$c = [2, 3];
echo array_unshift($c, 0, 1) . ":" . $c[0] . ":" . $c[3] . ":";
$d = ["x" => 1, 10 => 2, "y" => 3];
echo array_unshift($d, "A") . ":" . $d[0] . ":" . $d["x"] . ":" . $d[1] . ":" . $d["y"] . ":";
$e = [5];
echo call_user_func("array_push", $e, 6) . ":" . count($e) . ":" . $e[0] . ":";
$f = [7];
echo call_user_func_array("array_unshift", [$f, 6]) . ":" . count($f) . ":" . $f[0] . ":";
class EvalArrayPushUnshiftPropertyBox {
    public array $items = ["p"];
    public static array $staticItems = ["s"];
}
$box = new EvalArrayPushUnshiftPropertyBox();
echo array_push($box->items, "q", "r") . ":" . $box->items[2] . ":";
$name = "items";
echo array_unshift($box->{$name}, "o") . ":" . $box->items[0] . ":" . $box->items[3] . ":";
echo array_push(EvalArrayPushUnshiftPropertyBox::$staticItems, "t") . ":" . EvalArrayPushUnshiftPropertyBox::$staticItems[1] . ":";
$class = "EvalArrayPushUnshiftPropertyBox";
$staticName = "staticItems";
echo array_unshift($class::${$staticName}, "r") . ":" . EvalArrayPushUnshiftPropertyBox::$staticItems[0] . ":" . EvalArrayPushUnshiftPropertyBox::$staticItems[2] . ":";
return function_exists("array_push") && function_exists("array_unshift");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "3:3:3:1:A:4:0:3:4:A:1:2:3:2:1:5:2:1:7:3:r:4:o:r:2:t:3:r:t:"
    );
    assert_eq!(
        values.warnings,
        vec![
            "array_push(): Argument #1 ($array) must be passed by reference, value given",
            "array_unshift(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `array_push()` continues from a negative literal key.
///
/// `[-5 => "a"]` is a fresh hash whose next index is -4, so the pushed value
/// lands at -4. A later explicit key 3 places the pushed value at 4.
#[test]
fn execute_program_array_push_after_negative_key_continues_from_it() {
    let program = parse_fragment(
        br#"$a = [-5 => "a"];
array_push($a, "b");
echo $a[-4];
$b = [-5 => "a", 3 => "b"];
array_push($b, "c");
echo $b[4];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bc");
    assert_eq!(values.get(result), FakeValue::Null);
}
/// Verifies a freed `PHP_INT_MAX` key can be appended once, and the next append throws.
///
/// Covers `$a[]` and `array_push` after `unset`, the occupied-key rejection, a
/// two-value push that inserts the free maximum and then throws, and a literal
/// whose implicit element would reuse an occupied maximum. Measured against
/// PHP 8.2.33 through 8.5.9.
#[test]
fn execute_program_array_push_reuses_freed_php_int_max_then_rejects_the_next() {
    let program = parse_fragment(
        br#"$a = [PHP_INT_MAX => 1];
unset($a[PHP_INT_MAX]);
$a[] = 2;
echo $a[PHP_INT_MAX], ":";
try { $a[] = 3; echo "bad"; } catch (Error $e) { echo "append:", $e->getMessage(), ":"; }
echo $a[PHP_INT_MAX], ":";
$b = [PHP_INT_MAX => 1];
try { array_push($b, 9); echo "bad"; } catch (Error $e) { echo "push:", $e->getMessage(), ":"; }
echo $b[PHP_INT_MAX], ":";
$c = [PHP_INT_MAX => 1];
unset($c[PHP_INT_MAX]);
echo array_push($c, 2), ":", $c[PHP_INT_MAX], ":";
$d = [PHP_INT_MAX => 1];
unset($d[PHP_INT_MAX]);
try { array_push($d, 2, 3); echo "bad"; } catch (Error $e) { echo "two:", $e->getMessage(), ":"; }
echo $d[PHP_INT_MAX], ":", count($d), ":";
try { $lit = [PHP_INT_MAX => 1, 2]; echo "lit-ok"; } catch (Error $e) { echo "lit:", $e->getMessage(); }"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "2:append:Cannot add element to the array as the next element is already occupied:2:push:Cannot add element to the array as the next element is already occupied:1:1:2:two:Cannot add element to the array as the next element is already occupied:2:1:lit:Cannot add element to the array as the next element is already occupied"
    );
    assert_eq!(values.get(result), FakeValue::Null);
}
/// Verifies eval array mutators write aliases and preserve copied array sources.
#[test]
fn execute_program_array_mutators_preserve_aliases_and_cow() {
    let program = parse_fragment(
        br#"$original = [1, 2, 3];
$copy = $original;
array_pop($copy);
echo count($original) . ":" . $original[2] . ":" . count($copy) . ":";
$aliased = [4, 5];
$alias =& $aliased;
array_push($alias, 6);
echo count($aliased) . ":" . $aliased[2] . ":";
$sortOriginal = [3, 1];
$sortCopy = $sortOriginal;
sort($sortCopy);
echo $sortOriginal[0] . ":" . $sortCopy[0] . ":";
$popFn = array_pop(...);
$callableCopy = [7, 8];
echo $popFn($callableCopy) . ":" . count($callableCopy) . ":";
$sortFn = sort(...);
$callableSort = [9, 7];
$sortFn($callableSort);
echo $callableSort[0] . ":";
function eval_mutator_walk(&$value, $key) { $value = $value + $key + 1; }
$walkFn = array_walk(...);
$walked = [2];
$walkFn($walked, "eval_mutator_walk");
echo $walked[0] . ":";
$setFn = settype(...);
$typed = 10;
echo $setFn($typed, "string") ? gettype($typed) . ":" . $typed . ":" : "bad:";
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "3:3:2:3:6:3:1:8:1:7:3:string:10:");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `array_splice()` returns removed values and writes back writable lvalue calls.
#[test]
fn execute_program_dispatches_array_splice_builtin() {
    let program = parse_fragment(
            br#"$a = [10, 20, 30, 40];
$removed = array_splice($a, 1, 2);
echo count($removed) . ":" . $removed[0] . ":" . $removed[1] . ":" . count($a) . ":" . $a[1] . ":";
$b = ["x" => 1, 10 => 2, "y" => 3, 11 => 4];
$cut = array_splice(array: $b, offset: 1, length: 2);
echo $cut[0] . ":" . $cut["y"] . ":" . $b["x"] . ":" . $b[0] . ":";
$c = [1, 2, 3, 4];
$tail = call_user_func("array_splice", $c, -2, 1);
echo $tail[0] . ":" . count($c) . ":" . $c[2] . ":";
$d = [5, 6, 7];
$all = call_user_func_array("array_splice", ["array" => $d, "offset" => 1]);
echo count($all) . ":" . $all[0] . ":" . $all[1] . ":" . count($d) . ":";
$e = [1, 2, 3, 4];
$rep = array_splice($e, 1, 2, ["A", "B"]);
echo count($rep) . ":" . $rep[0] . ":" . $rep[1] . ":" . $e[0] . ":" . $e[1] . ":" . $e[2] . ":" . $e[3] . ":";
$f = ["x" => 1, 10 => 2, "y" => 3, 11 => 4];
$rep2 = array_splice(array: $f, offset: 1, length: 2, replacement: ["s" => "S", 9 => "N"]);
echo $rep2[0] . ":" . $rep2["y"] . ":" . $f["x"] . ":" . $f[0] . ":" . $f[1] . ":" . $f[2] . ":";
$g = [1, 2, 3];
$rep3 = array_splice($g, offset: 1, replacement: [9]);
echo count($rep3) . ":" . $rep3[0] . ":" . $rep3[1] . ":" . count($g) . ":" . $g[1] . ":";
$h = [1, 2, 3];
$removed2 = call_user_func_array("array_splice", ["array" => $h, "offset" => 1, "replacement" => [9]]);
echo count($removed2) . ":" . $removed2[0] . ":" . $removed2[1] . ":" . count($h) . ":" . $h[1] . ":";
class EvalArraySplicePropertyBox {
    public array $items = ["a", "b", "c"];
    public static array $staticItems = ["x", "y", "z"];
}
$box = new EvalArraySplicePropertyBox();
$propRemoved = array_splice($box->items, 1, 1, ["B"]);
echo count($propRemoved) . ":" . $propRemoved[0] . ":" . $box->items[1] . ":" . $box->items[2] . ":";
$name = "items";
$dynRemoved = array_splice($box->{$name}, 0, 1);
echo $dynRemoved[0] . ":" . count($box->items) . ":" . $box->items[0] . ":";
$staticRemoved = array_splice(EvalArraySplicePropertyBox::$staticItems, 1, 1);
echo $staticRemoved[0] . ":" . count(EvalArraySplicePropertyBox::$staticItems) . ":" . EvalArraySplicePropertyBox::$staticItems[1] . ":";
$class = "EvalArraySplicePropertyBox";
$staticName = "staticItems";
$dynStaticRemoved = array_splice($class::${$staticName}, 0, 1, ["w"]);
echo $dynStaticRemoved[0] . ":" . EvalArraySplicePropertyBox::$staticItems[0] . ":" . EvalArraySplicePropertyBox::$staticItems[1] . ":";
return function_exists("array_splice");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "2:20:30:2:40:2:3:1:4:3:4:3:2:6:7:3:2:2:3:1:A:B:4:2:3:1:S:N:4:2:2:3:2:9:2:2:3:3:2:1:b:B:c:a:2:B:y:2:z:x:w:z:"
    );
    assert_eq!(
        values.warnings,
        vec![
            "array_splice(): Argument #1 ($array) must be passed by reference, value given",
            "array_splice(): Argument #1 ($array) must be passed by reference, value given",
            "array_splice(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `sort()` and `rsort()` reindex writable array lvalues.
#[test]
fn execute_program_dispatches_sort_builtins() {
    let program = parse_fragment(
        br#"$a = [3, 1, 2];
echo sort($a) . ":" . $a[0] . $a[1] . $a[2] . ":";
$b = ["banana", "apple", "cherry"];
echo rsort(array: $b) . ":" . $b[0] . ":" . $b[2] . ":";
$c = ["x" => 3, "y" => 1, "z" => 2];
sort($c);
echo $c[0] . $c[1] . $c[2] . ":";
$d = [3, 1, 2];
echo call_user_func("sort", $d) . ":" . $d[0] . $d[1] . $d[2] . ":";
$e = [1, 2, 3];
echo call_user_func_array("rsort", ["array" => $e]) . ":" . $e[0] . ":" . $e[2] . ":";
class EvalSortPropertyBox {
    public array $items = [3, 1, 2];
    public static array $staticItems = ["b", "a"];
}
$box = new EvalSortPropertyBox();
echo sort($box->items) . ":" . $box->items[0] . $box->items[1] . $box->items[2] . ":";
$name = "items";
echo rsort($box->{$name}) . ":" . $box->items[0] . ":" . $box->items[2] . ":";
echo sort(EvalSortPropertyBox::$staticItems) . ":" . EvalSortPropertyBox::$staticItems[0] . EvalSortPropertyBox::$staticItems[1] . ":";
$class = "EvalSortPropertyBox";
$staticName = "staticItems";
echo rsort($class::${$staticName}) . ":" . EvalSortPropertyBox::$staticItems[0] . EvalSortPropertyBox::$staticItems[1] . ":";
return function_exists("sort") && function_exists("rsort");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:123:1:cherry:apple:123:1:312:1:1:3:1:123:1:3:1:1:ab:1:ba:"
    );
    assert_eq!(
        values.warnings,
        vec![
            "sort(): Argument #1 ($array) must be passed by reference, value given",
            "rsort(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval key-preserving array ordering builtins write back writable lvalue calls.
#[test]
fn execute_program_dispatches_key_preserving_sort_builtins() {
    let program = parse_fragment(
            br#"$a = ["x" => 3, "y" => 1, "z" => 2];
echo asort($a) . ":";
foreach ($a as $key => $value) { echo $key . $value; }
echo ":";
$b = ["x" => 1, "y" => 3, "z" => 2];
echo arsort(array: $b) . ":";
foreach ($b as $key => $value) { echo $key . $value; }
echo ":";
$c = ["b" => 1, "a" => 2, 3 => 4];
echo ksort($c) . ":";
foreach ($c as $key => $value) { echo $key . $value; }
echo ":";
$d = ["b" => 1, "a" => 2, 3 => 4];
echo krsort($d) . ":";
foreach ($d as $key => $value) { echo $key . $value; }
echo ":";
$e = ["x" => 2, "y" => 1];
echo call_user_func("asort", $e) . ":" . $e["x"] . $e["y"] . ":";
$f = ["b" => 1, "a" => 2];
echo call_user_func_array("krsort", ["array" => $f]) . ":" . $f["b"] . $f["a"] . ":";
class EvalKeySortPropertyBox {
    public array $items = ["x" => 2, "y" => 1];
    public static array $staticItems = ["b" => 1, "a" => 2];
}
$box = new EvalKeySortPropertyBox();
echo asort($box->items) . ":";
foreach ($box->items as $key => $value) { echo $key . $value; }
echo ":";
$name = "items";
echo arsort($box->{$name}) . ":";
foreach ($box->items as $key => $value) { echo $key . $value; }
echo ":";
echo ksort(EvalKeySortPropertyBox::$staticItems) . ":";
foreach (EvalKeySortPropertyBox::$staticItems as $key => $value) { echo $key . $value; }
echo ":";
$class = "EvalKeySortPropertyBox";
$staticName = "staticItems";
echo krsort($class::${$staticName}) . ":";
foreach (EvalKeySortPropertyBox::$staticItems as $key => $value) { echo $key . $value; }
echo ":";
return function_exists("asort") && function_exists("arsort") && function_exists("ksort") && function_exists("krsort");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:y1z2x3:1:y3z2x1:1:34a2b1:1:b1a234:1:21:1:12:1:y1x2:1:x2y1:1:a2b1:1:b1a2:"
    );
    assert_eq!(
        values.warnings,
        vec![
            "asort(): Argument #1 ($array) must be passed by reference, value given",
            "krsort(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval key sorting applies PHP's `$flags` through every call shape.
///
/// The modes have to change the ANSWER, not just be accepted: `img2` sorts before `img10`
/// only under `SORT_NATURAL`, `9` before `100` only under `SORT_STRING`, and `A`/`a` compare
/// equal under `SORT_FLAG_CASE` so a stable sort leaves them in insertion order.
///
/// The `call_user_func_array` line covers the dynamic binder, which now has a second
/// parameter name to bind. Its receiver is passed by value, so PHP warns and the array is
/// left exactly as it was.
#[test]
fn execute_program_applies_key_sort_flags() {
    let program = parse_fragment(
        br#"$a = ["img12" => 1, "img10" => 1, "img2" => 1, "IMG1" => 1];
echo ksort($a, SORT_NATURAL) . ":";
foreach ($a as $key => $value) { echo $key . ";"; }
echo ":";
$b = [10 => 1, 9 => 1, 100 => 1];
echo krsort($b, SORT_STRING) . ":";
foreach ($b as $key => $value) { echo $key . ";"; }
echo ":";
$c = ["b" => 1, "A" => 1, "a" => 1, "B" => 1];
echo ksort(flags: SORT_STRING | SORT_FLAG_CASE, array: $c) . ":";
foreach ($c as $key => $value) { echo $key . ";"; }
echo ":";
$d = ["x10" => 1, "x9" => 1];
echo call_user_func_array("ksort", ["array" => $d, "flags" => SORT_NATURAL]) . ":";
foreach ($d as $key => $value) { echo $key . ";"; }
echo ":";
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:IMG1;img2;img10;img12;:1:9;100;10;:1:A;a;b;B;:1:x10;x9;:"
    );
    assert_eq!(
        values.warnings,
        vec!["ksort(): Argument #1 ($array) must be passed by reference, value given"]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval natural sort builtins preserve keys and use natural string order.
#[test]
fn execute_program_dispatches_natural_sort_builtins() {
    let program = parse_fragment(
        br#"$a = ["img10", "img2", "img1"];
echo natsort($a) . ":";
foreach ($a as $key => $value) { echo $key . $value . ";"; }
echo ":";
$b = ["b" => "Img10", "a" => "img2", "c" => "IMG1"];
echo natcasesort(array: $b) . ":";
foreach ($b as $key => $value) { echo $key . $value . ";"; }
echo ":";
$c = ["x" => "b", "y" => "a"];
echo call_user_func("natsort", $c) . ":" . $c["x"] . $c["y"] . ":";
class EvalNaturalSortPropertyBox {
    public array $items = ["img10", "img2", "img1"];
    public static array $staticItems = ["b" => "Img10", "a" => "img2", "c" => "IMG1"];
}
$box = new EvalNaturalSortPropertyBox();
echo natsort($box->items) . ":";
foreach ($box->items as $key => $value) { echo $key . $value . ";"; }
echo ":";
$class = "EvalNaturalSortPropertyBox";
$staticName = "staticItems";
echo natcasesort($class::${$staticName}) . ":";
foreach (EvalNaturalSortPropertyBox::$staticItems as $key => $value) { echo $key . $value . ";"; }
echo ":";
return function_exists("natsort") && function_exists("natcasesort");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:2img1;1img2;0img10;:1:cIMG1;aimg2;bImg10;:1:ba:1:2img1;1img2;0img10;:1:cIMG1;aimg2;bImg10;:"
    );
    assert_eq!(
        values.warnings,
        vec!["natsort(): Argument #1 ($array) must be passed by reference, value given"]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval `shuffle()` reindexes writable array lvalues.
#[test]
fn execute_program_dispatches_shuffle_builtin() {
    let program = parse_fragment(
            br#"$a = ["x" => 1, "y" => 2];
echo shuffle($a) . ":" . (isset($a["x"]) ? "bad" : "reindexed") . ":" . count($a) . ":" . array_sum($a) . ":";
$b = ["x" => 1, "y" => 2];
echo call_user_func("shuffle", $b) . ":" . $b["x"] . $b["y"] . ":";
class EvalShufflePropertyBox {
    public array $items = ["x" => 1, "y" => 2];
    public static array $staticItems = ["a" => 3, "b" => 4];
}
$box = new EvalShufflePropertyBox();
echo shuffle($box->items) . ":" . (isset($box->items["x"]) ? "bad" : "prop") . ":" . count($box->items) . ":" . array_sum($box->items) . ":";
$class = "EvalShufflePropertyBox";
$staticName = "staticItems";
echo shuffle($class::${$staticName}) . ":" . (isset(EvalShufflePropertyBox::$staticItems["a"]) ? "bad" : "static") . ":" . count(EvalShufflePropertyBox::$staticItems) . ":" . array_sum(EvalShufflePropertyBox::$staticItems) . ":";
return function_exists("shuffle");"#,
        )
        .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "1:reindexed:2:3:1:12:1:prop:2:3:1:static:2:7:");
    assert_eq!(
        values.warnings,
        vec!["shuffle(): Argument #1 ($array) must be passed by reference, value given"]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval user-comparator sort builtins call callbacks and write back writable lvalues.
#[test]
fn execute_program_dispatches_user_sort_builtins() {
    let program = parse_fragment(
        br#"function eval_sort_cmp($left, $right) { echo "c"; return $left <=> $right; }
function eval_key_cmp($left, $right) { return strcmp($left, $right); }
function eval_sort_quiet_cmp($left, $right) { return $left <=> $right; }
$a = [3, 1, 2];
echo usort($a, "eval_sort_cmp") . ":";
foreach ($a as $value) { echo $value; }
echo ":";
$b = ["b" => 1, "a" => 3, "c" => 2];
echo uasort(array: $b, callback: "eval_sort_cmp") . ":";
foreach ($b as $key => $value) { echo $key . $value; }
echo ":";
$c = ["b" => 1, "a" => 2];
echo uksort($c, "eval_key_cmp") . ":";
foreach ($c as $key => $value) { echo $key . $value; }
echo ":";
$d = [2, 1];
echo call_user_func("usort", $d, "eval_sort_cmp") . ":" . $d[0] . $d[1] . ":";
class EvalUserSortPropertyBox {
    public array $items = [3, 1, 2];
    public static array $staticItems = ["b" => 1, "a" => 2];
}
$box = new EvalUserSortPropertyBox();
echo usort($box->items, "eval_sort_quiet_cmp") . ":";
foreach ($box->items as $value) { echo $value; }
echo ":";
$name = "items";
echo usort($box->{$name}, "eval_sort_quiet_cmp") . ":" . $box->items[0] . $box->items[2] . ":";
$class = "EvalUserSortPropertyBox";
$staticName = "staticItems";
echo uksort($class::${$staticName}, "eval_key_cmp") . ":";
foreach (EvalUserSortPropertyBox::$staticItems as $key => $value) { echo $key . $value; }
echo ":";
return function_exists("usort") && function_exists("uasort") && function_exists("uksort");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "ccc1:123:ccc1:b1c2a3:1:a2b1:c1:21:1:123:1:13:1:a2b1:"
    );
    assert_eq!(
        values.warnings,
        vec!["usort(): Argument #1 ($array) must be passed by reference, value given"]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies eval internal array pointer builtins read and move the cursor like PHP.
#[test]
fn execute_program_dispatches_array_pointer_builtins() {
    let program = parse_fragment(
        br#"$a = [1, 2, 3];
echo key($a) . ":" . current($a) . ":";
echo next($a) . ":" . key($a) . ":";
echo prev($a) . ":" . key($a) . ":";
echo prev($a) . ":";
echo (key($a) === null ? "NULL" : "K") . ":";
echo (current($a) === false ? "FALSE" : "C") . ":";
echo next($a) . ":";
echo (key($a) === null ? "NULL" : "K") . ":";
echo reset($a) . ":" . key($a) . ":";
echo end($a) . ":" . key($a) . ":";
echo next($a) . ":";
echo (key($a) === null ? "NULL" : "K") . ":";
echo prev($a) . ":";
echo (key($a) === null ? "NULL" : "K") . ":";
return function_exists("key") && function_exists("current") && function_exists("next")
    && function_exists("prev") && function_exists("reset") && function_exists("end");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "0:1:2:1:1:0::NULL:FALSE::NULL:1:0:3:2::NULL::NULL:");
    assert!(values.warnings.is_empty());
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval internal array pointers survive foreach and follow assoc key order.
#[test]
fn execute_program_array_pointer_builtins_track_assoc_empty_and_replaced_arrays() {
    let program = parse_fragment(
        br#"$b = ["x" => 1, "y" => 2];
echo key($b) . ":" . current($b) . ":";
echo next($b) . ":" . key($b) . ":";
foreach ($b as $k => $v) { echo $k . $v; }
echo ":" . key($b) . ":";
echo current(array: $b) . ":" . key(array: $b) . ":";
echo (next(array: $b) === false ? "FALSE" : "N") . ":" . (key($b) === null ? "NULL" : "K") . ":";
$e = [];
echo (key($e) === null ? "NULL" : "K") . ":";
echo (current($e) === false ? "FALSE" : "C") . ":";
echo (reset($e) === false ? "FALSE" : "R") . ":";
echo (end($e) === false ? "FALSE" : "E") . ":";
echo (next($e) === false ? "FALSE" : "N") . ":";
echo (prev($e) === false ? "FALSE" : "P") . ":";
$c = [1, 2, 3];
next($c);
$c = [4, 5, 6];
echo key($c) . ":" . current($c) . ":";
return function_exists("reset");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "x:1:2:y:x1y2:y:2:y:FALSE:NULL:NULL:FALSE:FALSE:FALSE:FALSE:FALSE:0:4:"
    );
    assert!(values.warnings.is_empty());
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
/// Verifies eval internal array pointer movers warn and skip writeback on by-value calls.
#[test]
fn execute_program_array_pointer_builtins_warn_on_by_value_calls() {
    let program = parse_fragment(
        br#"$d = [1, 2, 3];
next($d);
echo call_user_func("next", $d) . ":" . key($d) . ":";
echo call_user_func("key", $d) . ":" . call_user_func("current", $d) . ":";
echo call_user_func_array("reset", [$d]) . ":" . key($d) . ":";
echo call_user_func("end", $d) . ":" . key($d) . ":";
$f = "next";
echo $f($d) . ":" . key($d) . ":";
return function_exists("prev");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "3:1:1:2:1:1:3:1:3:2:");
    assert_eq!(
        values.warnings,
        vec![
            "next(): Argument #1 ($array) must be passed by reference, value given",
            "reset(): Argument #1 ($array) must be passed by reference, value given",
            "end(): Argument #1 ($array) must be passed by reference, value given",
        ]
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}
