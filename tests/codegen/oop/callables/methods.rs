//! Purpose:
//! Integration or regression tests for object-oriented callable codegen, including captured method
//! and static first-class callables used through direct calls, indirect calls, and callback builtins.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies object-syntax first-class callables can target an accessible static method.
#[test]
fn test_object_syntax_first_class_callable_to_static_method() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    private static function normalize(string $value): string {
        return strtoupper($value);
    }

    public function run(): string {
        $normalize = $this->NoRmAlIzE(...);
        return $normalize('ok');
    }
}

echo (new Formatter())->run();
"#,
    );
    assert_eq!(out, "OK");
}

/// Tests an instance method captured as a first-class callable is passed to `call_user_func`
/// and the captured receiver is correctly bound on invocation.
#[test]
fn test_first_class_callable_instance_method_call_user_func_with_capture() {
    let out = compile_and_run(
        r#"<?php
class MathBox {
    public function add_seven($n) {
        return $n + 7;
    }
}

$box = new MathBox();
$fn = $box->add_seven(...);
echo call_user_func($fn, 5);
"#,
    );
    assert_eq!(out, "12");
}

/// Tests an inline instance method callable passed directly to `call_user_func` with
/// receiver bound via the temporary object expression.
#[test]
fn test_first_class_callable_inline_instance_method_call_user_func_with_capture() {
    let out = compile_and_run(
        r#"<?php
class Greeter {
    public function greet($name) {
        return "Hi " . $name;
    }
}

$greeter = new Greeter();
echo call_user_func($greeter->greet(...), "Ada");
"#,
    );
    assert_eq!(out, "Hi Ada");
}

/// Tests an instance method first-class callable passed to `call_user_func_array`, verifying
/// that the variadic array is correctly spread into positional parameters.
#[test]
fn test_first_class_callable_instance_method_call_user_func_array_with_capture() {
    let out = compile_and_run(
        r#"<?php
class MathBox {
    public function combine($a, $b) {
        return $a * 10 + $b;
    }
}

$box = new MathBox();
$fn = $box->combine(...);
echo call_user_func_array($fn, [3, 4]);
"#,
    );
    assert_eq!(out, "34");
}

/// `call_user_func()` cannot pass a value argument by reference, even when the callback is a
/// first-class callable: PHP 8 reports the by-reference warning and leaves the variable as is.
#[test]
fn test_call_user_func_first_class_callable_warns_on_by_ref_parameter() {
    let output = compile_and_run_capture(
        r#"<?php
function bump(&$n) {
    $n = $n + 1;
}

$f = bump(...);
$value = 5;
call_user_func($f, $value);
echo $value;
"#,
    );
    assert_eq!(output.stdout, "5");
    assert!(
        output.stderr.contains("must be passed by reference"),
        "missing by-reference warning: {}",
        output.stderr
    );
}

/// `call_user_func()` cannot pass a value argument by reference: PHP 8 reports the
/// by-reference warning and leaves the caller's variable unchanged, even through a closure
/// alias.
#[test]
fn test_call_user_func_closure_alias_warns_on_by_ref_parameter() {
    let output = compile_and_run_capture(
        r#"<?php
$f = function (&$x) {
    $x = $x + 1;
};
$g = $f;
$value = 5;
call_user_func($g, $value);
echo $value;
"#,
    );
    assert_eq!(output.stdout, "5");
    assert!(
        output.stderr.contains("must be passed by reference"),
        "missing by-reference warning: {}",
        output.stderr
    );
}

/// Tests that an instance method called directly with multiple by-ref array parameters
/// correctly propagates modifications to both arrays.
#[test]
fn test_instance_method_preserves_multiple_byref_array_params() {
    let out = compile_and_run(
        r#"<?php
class Foo {
    public function bar(array &$a, array &$b): void {
        $a[0] = 1;
        $b[0] = 2;
    }
}

$x = [0];
$y = [0];
$foo = new Foo();
$foo->bar($x, $y);
echo $x[0];
echo $y[0];
"#,
    );
    assert_eq!(out, "12");
}

/// Tests that an instance method by-ref array write that grows storage publishes the
/// reallocated array pointer back to the caller variable.
#[test]
fn test_instance_method_byref_array_param_storeback_after_growth() {
    let out = compile_and_run(
        r#"<?php
class Foo {
    public function grow(array &$a): void {
        $a[2] = 7;
    }
}

$x = [0];
$foo = new Foo();
$foo->grow($x);
echo $x[2];
"#,
    );
    assert_eq!(out, "7");
}

/// Tests an instance method captured as a first-class callable and invoked via an indirect
/// variable call expression `$fn(...)`, verifying the receiver and arguments are bound
/// correctly.
#[test]
fn test_first_class_callable_instance_method_indirect_call() {
    let out = compile_and_run(
        r#"<?php
class Greeter {
    public function greet($name) {
        return "Hello " . $name;
    }
}

$greeter = new Greeter();
$fn = $greeter->greet(...);
echo $fn("Ada");
"#,
    );
    assert_eq!(out, "Hello Ada");
}

/// Verifies method first-class callable variables invoke the receiver captured in
/// the descriptor, even after the source receiver variable is reassigned.
#[test]
fn test_first_class_callable_instance_method_variable_uses_captured_receiver_after_reassign() {
    let out = compile_and_run(
        r#"<?php
class Label {
    public function __construct(private string $name) {}

    public function read(): string {
        return $this->name;
    }
}

$box = new Label("old");
$fn = $box->read(...);
$box = new Label("new");
echo $fn();
"#,
    );
    assert_eq!(out, "old");
}

/// Verifies descriptor invocation for method first-class callable variables applies
/// named arguments and defaults while keeping the captured receiver environment.
#[test]
fn test_first_class_callable_instance_method_variable_named_args_use_descriptor_metadata() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public function __construct(private string $prefix) {}

    public function format(string $value, string $suffix = "!"): string {
        return $this->prefix . $value . $suffix;
    }
}

$formatter = new Formatter("old:");
$fn = $formatter->format(...);
$formatter = new Formatter("new:");
echo $fn(value: "Ada");
"#,
    );
    assert_eq!(out, "old:Ada!");
}

/// Tests an instance method captured as a first-class callable and passed to `array_map`,
/// verifying integer return values are correctly captured and accessed in the result array.
#[test]
fn test_first_class_callable_instance_method_array_map_with_capture() {
    let out = compile_and_run(
        r#"<?php
class MathBox {
    public function triple($n) {
        return $n * 3;
    }
}

$box = new MathBox();
$fn = $box->triple(...);
$values = array_map($fn, [1, 2, 3]);
echo $values[0];
echo ":";
echo $values[2];
"#,
    );
    assert_eq!(out, "3:9");
}

/// Verifies callback runtimes preserve a method first-class callable receiver when
/// the descriptor is passed through a callable parameter before `array_map()`.
#[test]
fn test_first_class_callable_method_parameter_array_map_uses_descriptor_receiver() {
    let out = compile_and_run(
        r#"<?php
class Bumper {
    public function __construct(private int $base) {}

    public function add(int $n): int {
        return $this->base + $n;
    }
}

function run(callable $cb): void {
    $values = array_map($cb, [1, 2]);
    echo $values[0];
    echo ":";
    echo $values[1];
}

$box = new Bumper(10);
$fn = $box->add(...);
$box = new Bumper(100);
run($fn);
"#,
    );
    assert_eq!(out, "11:12");
}

/// Tests an inline instance method callable passed directly to `array_map` with the receiver
/// bound from a temporary object, and return values are accessed from the result array.
#[test]
fn test_first_class_callable_inline_instance_method_array_map_with_capture() {
    let out = compile_and_run(
        r#"<?php
class MathBox {
    public function double($n) {
        return $n * 2;
    }
}

$box = new MathBox();
$values = array_map($box->double(...), [2, 4]);
echo $values[0];
echo ":";
echo $values[1];
"#,
    );
    assert_eq!(out, "4:8");
}

/// Tests `array_map` with an inline instance method first-class callable that returns a string.
/// Verifies both key and value string results are correctly stored and retrieved from the
/// result array.
#[test]
fn test_first_class_callable_inline_instance_method_array_map_string_return_with_capture() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public function bracket(string $value): string {
        return "[" . $value . "]";
    }
}

$formatter = new Formatter();
$values = array_map($formatter->bracket(...), ["a", "b"]);
echo $values[0];
echo ":";
echo $values[1];
"#,
    );
    assert_eq!(out, "[a]:[b]");
}

/// Verifies that descriptor-backed `array_map` can invoke a runtime-selected receiver method.
#[test]
fn test_array_map_accepts_complex_captured_callable_expression() {
    let out = compile_and_run(
        r#"<?php
class RuntimeMapper {
    public $offset;

    public function __construct($offset) {
        $this->offset = $offset;
    }

    public function add($value) {
        return $value + $this->offset;
    }
}

$left = new RuntimeMapper(10);
$right = new RuntimeMapper(20);
$use_left = false;
$values = array_map($use_left ? $left->add(...) : $right->add(...), [1, 2]);
echo $values[0];
echo ",";
echo $values[1];
"#,
    );
    assert_eq!(out, "21,22");
}

/// Verifies that descriptor-backed `array_map` transfers string results without dangling Mixed storage.
#[test]
fn test_array_map_accepts_complex_captured_callable_expression_string_return() {
    let out = compile_and_run(
        r#"<?php
class RuntimeFormatter {
    public $prefix;

    public function __construct($prefix) {
        $this->prefix = $prefix;
    }

    public function tag(string $value): string {
        return $this->prefix . $value;
    }
}

$left = new RuntimeFormatter("L:");
$right = new RuntimeFormatter("R:");
$use_left = false;
$values = array_map($use_left ? $left->tag(...) : $right->tag(...), ["a", "b"]);
echo $values[0];
echo ",";
echo $values[1];
"#,
    );
    assert_eq!(out, "R:a,R:b");
}

/// Tests `array_filter` with an instance method first-class callable, verifying the filtered
/// array contains only elements for which the predicate returns true.
#[test]
fn test_first_class_callable_inline_instance_method_array_filter_with_capture() {
    let out = compile_and_run(
        r#"<?php
class FilterBox {
    public function keep($n) {
        return $n > 2;
    }
}

$box = new FilterBox();
$values = array_filter([1, 3, 4], $box->keep(...));
echo count($values);
foreach ($values as $value) {
    echo ":";
    echo $value;
}
"#,
    );
    assert_eq!(out, "2:3:4");
}

/// Tests that `array_filter` evaluates its array argument before constructing the method
/// callable receiver, confirming left-to-right evaluation order.
#[test]
fn test_array_filter_evaluates_array_before_method_callable_receiver() {
    let out = compile_and_run(
        r#"<?php
function values() {
    echo "array:";
    return [1, 3];
}

class FilterBox {
    public function __construct() {
        echo "receiver:";
    }

    public function keep($n) {
        return $n > 1;
    }
}

$values = array_filter(values(), (new FilterBox())->keep(...));
echo count($values);
"#,
    );
    assert_eq!(out, "array:receiver:1");
}

/// Tests that an instance method first-class callable correctly propagates by-ref parameter
/// modifications when invoked via indirect call expression.
#[test]
fn test_first_class_callable_instance_method_preserves_by_ref_params() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public function bump(&$n) {
        $n = $n + 2;
    }
}

$counter = new Counter();
$fn = $counter->bump(...);
$value = 5;
$fn($value);
echo $value;
"#,
    );
    assert_eq!(out, "7");
}

/// Tests that a parameter name that shadows the variable name of a captured receiver does
/// not interfere with the callable's ability to bind and invoke the method correctly.
#[test]
fn test_first_class_callable_instance_method_receiver_name_can_match_param() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function add($box) {
        return $box + 1;
    }
}

$box = new Box();
$fn = $box->add(...);
echo $fn(10);
"#,
    );
    assert_eq!(out, "11");
}

/// Tests a static method using late static binding captured as a first-class callable and
/// invoked via an indirect call, verifying the correct class is resolved at runtime.
#[test]
fn test_first_class_callable_static_late_bound_method_indirect_call() {
    let out = compile_and_run(
        r#"<?php
class BaseMaker {
    public static function run() {
        $fn = static::label(...);
        return $fn();
    }

    public static function label() {
        return "base";
    }
}

class ChildMaker extends BaseMaker {
    public static function label() {
        return "child";
    }
}

echo BaseMaker::run();
echo ":";
echo ChildMaker::run();
"#,
    );
    assert_eq!(out, "base:child");
}

/// Tests a static method using late static binding captured inside an instance method and
/// invoked indirectly, verifying the static context is correctly resolved to the runtime
/// class of the object on which `run()` was called.
#[test]
fn test_first_class_callable_static_late_bound_from_instance_method() {
    let out = compile_and_run(
        r#"<?php
class BaseInstanceMaker {
    public function run() {
        $fn = static::label(...);
        return $fn();
    }

    public static function label() {
        return "base";
    }
}

class ChildInstanceMaker extends BaseInstanceMaker {
    public static function label() {
        return "child";
    }
}

$base = new BaseInstanceMaker();
$child = new ChildInstanceMaker();
echo $base->run();
echo ":";
echo $child->run();
"#,
    );
    assert_eq!(out, "base:child");
}

/// Tests a static method using late static binding passed to `array_map` inside a static
/// method, verifying each subclass resolves its own static context when the mapper is
/// inherited.
#[test]
fn test_first_class_callable_static_late_bound_array_map_with_capture() {
    let out = compile_and_run(
        r#"<?php
class BaseMapper {
    public static function run() {
        $values = array_map(static::offset(...), [1, 2]);
        echo $values[0];
        echo ":";
        echo $values[1];
    }

    public static function offset($n) {
        return $n + 10;
    }
}

class ChildMapper extends BaseMapper {
    public static function offset($n) {
        return $n + 20;
    }
}

BaseMapper::run();
echo "|";
ChildMapper::run();
"#,
    );
    assert_eq!(out, "11:12|21:22");
}

/// Tests an instance method captured as a first-class callable and passed to `array_reduce`,
/// verifying the carry and item arguments are correctly folded with the offset.
#[test]
fn test_first_class_callable_instance_method_array_reduce_with_capture() {
    let out = compile_and_run(
        r#"<?php
class Reducer {
    public function add_offset($carry, $item) {
        return $carry + $item + 10;
    }
}

$reducer = new Reducer();
$fn = $reducer->add_offset(...);
echo array_reduce([1, 2], $fn, 0);
"#,
    );
    assert_eq!(out, "23");
}

/// Tests that `array_reduce` evaluates arguments left-to-right: array first, then the
/// method callable receiver, then the initial value, confirming evaluation order.
#[test]
fn test_array_reduce_evaluates_args_left_to_right_for_method_callable() {
    let out = compile_and_run(
        r#"<?php
function values() {
    echo "array:";
    return [1, 2];
}

function initial() {
    echo "initial:";
    return 0;
}

class Reducer {
    public function __construct() {
        echo "receiver:";
    }

    public function add($carry, $item) {
        return $carry + $item;
    }
}

echo array_reduce(values(), (new Reducer())->add(...), initial());
"#,
    );
    assert_eq!(out, "array:receiver:initial:3");
}

/// Tests that `array_filter` accepts a conditional expression producing a non-captured
/// first-class callable (function reference), verifying complex callable expressions work.
#[test]
fn test_array_filter_accepts_complex_noncaptured_callable_expression() {
    let out = compile_and_run(
        r#"<?php
function keep_even($n) {
    return $n % 2 == 0;
}

function keep_big($n) {
    return $n > 2;
}

$use_even = true;
$values = array_filter([1, 2, 3, 4], $use_even ? keep_even(...) : keep_big(...));
echo count($values);
foreach ($values as $value) {
    echo ":";
    echo $value;
}
"#,
    );
    assert_eq!(out, "2:2:4");
}

/// Verifies that `array_filter` can invoke a runtime-selected captured method descriptor.
#[test]
fn test_array_filter_accepts_complex_captured_callable_expression() {
    let out = compile_and_run(
        r#"<?php
class FilterBox {
    public $limit;

    public function __construct($limit) {
        $this->limit = $limit;
    }

    public function keep($n) {
        return $n > $this->limit;
    }
}

$left = new FilterBox(2);
$right = new FilterBox(3);
$use_left = false;
$values = array_filter([1, 3, 4, 5], $use_left ? $left->keep(...) : $right->keep(...));
echo count($values);
foreach ($values as $value) {
    echo ":";
    echo $value;
}
"#,
    );
    assert_eq!(out, "2:4:5");
}

/// Verifies that descriptor-backed `array_filter` preserves string callback ABI arguments.
#[test]
fn test_array_filter_complex_captured_callable_expression_with_strings() {
    let out = compile_and_run(
        r#"<?php
class PrefixBox {
    public $prefix;

    public function __construct($prefix) {
        $this->prefix = $prefix;
    }

    public function keep(string $value): bool {
        return str_starts_with($value, $this->prefix);
    }
}

$left = new PrefixBox("a");
$right = new PrefixBox("b");
$use_left = false;
$values = array_filter(["aa", "ba", "bb"], $use_left ? $left->keep(...) : $right->keep(...));
echo count($values);
foreach ($values as $value) {
    echo ":";
    echo $value;
}
"#,
    );
    assert_eq!(out, "2:ba:bb");
}

/// Verifies that descriptor-backed `array_reduce` can invoke a runtime-selected receiver method.
#[test]
fn test_array_reduce_accepts_complex_captured_callable_expression() {
    let out = compile_and_run(
        r#"<?php
class RuntimeReducer {
    public $bonus;

    public function __construct($bonus) {
        $this->bonus = $bonus;
    }

    public function add($carry, $item) {
        return $carry + $item + $this->bonus;
    }
}

$left = new RuntimeReducer(1);
$right = new RuntimeReducer(10);
$use_left = false;
echo array_reduce([1, 2], $use_left ? $left->add(...) : $right->add(...), 0);
"#,
    );
    assert_eq!(out, "23");
}

/// Verifies that descriptor-backed `array_walk` consumes ignored callback results safely.
#[test]
fn test_array_walk_accepts_complex_captured_callable_expression() {
    let out = compile_and_run(
        r#"<?php
class RuntimeWalker {
    public $offset;

    public function __construct($offset) {
        $this->offset = $offset;
    }

    public function show($value) {
        echo $value + $this->offset;
        echo ",";
    }
}

$left = new RuntimeWalker(10);
$right = new RuntimeWalker(20);
$use_left = false;
$items = [1, 2];
array_walk($items, $use_left ? $left->show(...) : $right->show(...));
"#,
    );
    assert_eq!(out, "21,22,");
}

/// Tests an instance method captured as a first-class callable and passed to `array_walk`,
/// verifying the callable receives each item and writes output for each element.
#[test]
fn test_first_class_callable_instance_method_array_walk_with_capture() {
    let out = compile_and_run(
        r#"<?php
class Walker {
    public function show($item) {
        echo $item + 5;
        echo ":";
    }
}

$walker = new Walker();
$items = [1, 2];
array_walk($items, $walker->show(...));
"#,
    );
    assert_eq!(out, "6:7:");
}

/// Tests an instance method captured as a first-class callable and passed to `usort`, verifying
/// the comparator correctly reorders the array and the sorted result is echoed.
#[test]
fn test_first_class_callable_instance_method_usort_with_capture() {
    let out = compile_and_run(
        r#"<?php
class Sorter {
    public function desc($a, $b) {
        return $b - $a;
    }
}

$sorter = new Sorter();
$values = [1, 3, 2];
usort($values, $sorter->desc(...));
foreach ($values as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "321");
}

/// Tests an instance method captured as a first-class callable and passed to `uksort`, verifying
/// the comparator correctly reorders the array by string keys.
#[test]
fn test_first_class_callable_instance_method_uksort_with_capture() {
    let out = compile_and_run(
        r#"<?php
class KeySorter {
    public function desc($a, $b) {
        return $b - $a;
    }
}

$sorter = new KeySorter();
$values = [1, 3, 2];
uksort($values, $sorter->desc(...));
foreach ($values as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "231");
}

/// Tests an instance method captured as a first-class callable and passed to `uasort`, verifying
/// the associative array is sorted by values while preserving string keys.
#[test]
fn test_first_class_callable_instance_method_uasort_with_capture() {
    let out = compile_and_run(
        r#"<?php
class ValueSorter {
    public function asc($a, $b) {
        return $a - $b;
    }
}

$sorter = new ValueSorter();
$values = [3, 1, 2];
uasort($values, $sorter->asc(...));
foreach ($values as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "123");
}

/// Verifies runtime-selected sort comparator descriptors preserve receiver environments.
#[test]
fn test_runtime_selected_instance_method_sort_callbacks_preserve_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
class RuntimeSorter {
    private bool $descending;

    public function __construct(bool $descending) {
        $this->descending = $descending;
    }

    public function compare($a, $b) {
        if ($this->descending) {
            return $b - $a;
        }
        return $a - $b;
    }
}

$ascending = new RuntimeSorter(false);
$descending = new RuntimeSorter(true);
$use_descending = true;

$usorted = [1, 3, 2];
usort($usorted, $use_descending ? $descending->compare(...) : $ascending->compare(...));
foreach ($usorted as $value) {
    echo $value;
}
echo ":";

$uksorted = [1, 3, 2];
uksort($uksorted, $use_descending ? $descending->compare(...) : $ascending->compare(...));
foreach ($uksorted as $value) {
    echo $value;
}
echo ":";

$uasorted = [1, 3, 2];
uasort($uasorted, $use_descending ? $descending->compare(...) : $ascending->compare(...));
foreach ($uasorted as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "321:231:321");
}

/// Tests a static method using late static binding passed to `array_reduce` inside a static
/// method, verifying each subclass's static context is preserved when the reducer is inherited.
#[test]
fn test_first_class_callable_static_late_bound_array_reduce_with_capture() {
    let out = compile_and_run(
        r#"<?php
class BaseReducer {
    public static function run() {
        return array_reduce([1, 2], static::add(...), 0);
    }

    public static function add($carry, $item) {
        return $carry + $item + 10;
    }
}

class ChildReducer extends BaseReducer {
    public static function add($carry, $item) {
        return $carry + $item + 20;
    }
}

echo BaseReducer::run();
echo ":";
echo ChildReducer::run();
"#,
    );
    assert_eq!(out, "23:43");
}

/// Tests late-static-bound static method callables across all remaining callback runtimes:
/// `array_reduce`, `array_walk`, `usort`, `uksort`, and `uasort` in a single static method,
/// verifying each subclass correctly resolves its own static context in each context.
#[test]
fn test_first_class_callable_static_late_bound_remaining_callback_runtimes_with_capture() {
    let out = compile_and_run(
        r#"<?php
class BaseCallbacks {
    public static function run() {
        echo array_reduce([1, 2], static::add(...), 0);
        echo ":";
        $walked = [1, 2];
        array_walk($walked, static::show(...));
        echo ":";

        $usorted = [1, 3, 2];
        usort($usorted, static::compare(...));
        foreach ($usorted as $value) {
            echo $value;
        }
        echo ":";

        $uksorted = [1, 3, 2];
        uksort($uksorted, static::compare(...));
        foreach ($uksorted as $value) {
            echo $value;
        }
        echo ":";

        $uasorted = [1, 3, 2];
        uasort($uasorted, static::compare(...));
        foreach ($uasorted as $value) {
            echo $value;
        }
    }

    public static function add($carry, $item) {
        return $carry + $item + 10;
    }

    public static function show($item) {
        echo $item + 10;
        echo ",";
    }

    public static function compare($a, $b) {
        return $b - $a;
    }
}

class ChildCallbacks extends BaseCallbacks {
    public static function add($carry, $item) {
        return $carry + $item + 20;
    }

    public static function show($item) {
        echo $item + 20;
        echo ",";
    }

    public static function compare($a, $b) {
        return $a - $b;
    }
}

BaseCallbacks::run();
echo "|";
ChildCallbacks::run();
"#,
    );
    assert_eq!(out, "23:11,12,:321:231:321|43:21,22,:123:132:123");
}

/// Tests an instance method first-class callable invoked immediately via an expression call
/// `$obj->method(...)(...)` without an intermediate variable assignment, verifying the
/// receiver is correctly captured and bound at the point of call.
#[test]
fn test_direct_first_class_callable_instance_method_expr_call() {
    let out = compile_and_run(
        r#"<?php
class Greeter {
    public function greet($name) {
        return "Hi " . $name;
    }
}

$greeter = new Greeter();
echo ($greeter->greet(...))("Ada");
"#,
    );
    assert_eq!(out, "Hi Ada");
}

/// Tests that in an expression-callable invocation `($obj->method(...))(args...)`, the
/// receiver (object) is evaluated before the arguments, confirming left-to-right evaluation.
#[test]
fn test_direct_first_class_callable_expr_call_evaluates_receiver_before_args() {
    let out = compile_and_run(
        r#"<?php
class Greeter {
    public function __construct() {
        echo "receiver:";
    }

    public function greet($name) {
        return $name;
    }
}

function name_arg() {
    echo "arg:";
    return "Ada";
}

echo ((new Greeter())->greet(...))(name_arg());
"#,
    );
    assert_eq!(out, "receiver:arg:Ada");
}

/// Tests a captured first-class callable stored in a variable, then invoked via a
/// parenthesized variable expression call `($fn)(...)`, verifying the method is correctly
/// dispatched with the captured receiver.
#[test]
fn test_parenthesized_captured_first_class_callable_variable_expr_call() {
    let out = compile_and_run(
        r#"<?php
class Bumper {
    public function apply($n) {
        return $n + 7;
    }
}

$bumper = new Bumper();
$fn = $bumper->apply(...);
echo ($fn)(5);
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies a direct instance method call with a typed variadic tail keeps all
/// trailing arguments before the first-class callable regression below.
#[test]
fn test_direct_instance_method_string_variadic_count() {
    let out = compile_and_run(
        r#"<?php
class DirectVariadicMethodBox {
    public function join(string $head, string ...$tail): string {
        return $head . ":" . count($tail);
    }
}

$box = new DirectVariadicMethodBox();
echo $box->join("A", "B", "C");
"#,
    );
    assert_eq!(out, "A:2");
}

/// Tests a captured first-class callable for an instance method with a variadic
/// signature, verifying the variadic tail is packed before the bound method call.
#[test]
fn test_captured_first_class_callable_instance_method_variadic_call() {
    let out = compile_and_run(
        r#"<?php
class VariadicMethodBox {
    public function join(string $head, string ...$tail): string {
        return $head . ":" . count($tail);
    }
}

$box = new VariadicMethodBox();
$fn = $box->join(...);
echo $fn("A", "B", "C");
"#,
    );
    assert_eq!(out, "A:2");
}

/// Tests a first-class callable where the method's receiver captures a private property
/// from the outer scope, verifying the non-local state is correctly preserved across
/// callable invocation.
#[test]
fn test_first_class_callable_non_local_method_receiver() {
    let out = compile_and_run(
        r#"<?php
class Greeter {
    public function __construct(private string $prefix) {}

    public function greet(string $name): string {
        return $this->prefix . $name;
    }
}

$fn = (new Greeter("Hi "))->greet(...);
echo $fn("Ada");
"#,
    );
    assert_eq!(out, "Hi Ada");
}

/// Verifies callable-array variables use descriptor callback environments in array runtimes.
#[test]
fn test_callable_array_variable_callback_runtimes_preserve_receiver() {
    let out = compile_and_run(
        r#"<?php
class CallableArrayRuntimeBox {
    public int $limit = 0;
    public int $offset = 0;
    public bool $descending = false;

    public function keep($value): bool {
        return $value > $this->limit;
    }

    public function add($carry, $item): int {
        return $carry + $item + $this->offset;
    }

    public function show($item): void {
        echo $item + $this->offset;
        echo ",";
    }

    public function compare($a, $b): int {
        if ($this->descending) {
            return $b - $a;
        }
        return $a - $b;
    }
}

$box = new CallableArrayRuntimeBox();
$box->limit = 2;
$box->offset = 10;
$box->descending = true;

$filter = [$box, "keep"];
$reduce = [$box, "add"];
$walk = [$box, "show"];
$sort = [$box, "compare"];

$box = new CallableArrayRuntimeBox();
$box->limit = 100;
$box->offset = 100;
$box->descending = false;

$filtered = array_filter([1, 3, 4], $filter);
foreach ($filtered as $value) {
    echo $value;
}
echo ":";
echo array_reduce([1, 2], $reduce, 0);
echo ":";
$walked = [1, 2];
array_walk($walked, $walk);
echo ":";

$usorted = [1, 3, 2];
usort($usorted, $sort);
foreach ($usorted as $value) {
    echo $value;
}
echo ":";

$uksorted = [1, 3, 2];
uksort($uksorted, $sort);
foreach ($uksorted as $value) {
    echo $value;
}
echo ":";

$uasorted = [1, 3, 2];
uasort($uasorted, $sort);
foreach ($uasorted as $value) {
    echo $value;
}
"#,
    );
    assert_eq!(out, "34:23:11,12,:321:231:321");
}

/// Verifies an interface-typed receiver resolves a first-class method callable through the
/// concrete implementor selected by the runtime class id.
#[test]
fn test_first_class_callable_interface_receiver() {
    let out = compile_and_run(
        r#"<?php
interface ValueResolverInterface {
    public function resolveValue(string $value): string;
}

final class PrefixValueResolver implements ValueResolverInterface {
    public function resolveValue(string $value): string {
        return "resolved:" . $value;
    }
}

function invokeResolver(ValueResolverInterface $resolver): string {
    $callable = $resolver->resolveValue(...);
    return $callable("ok");
}

echo invokeResolver(new PrefixValueResolver());
"#,
    );
    assert_eq!(out, "resolved:ok");
}

/// Verifies a literal `[Class::class, 'method']` callback reaches a private or protected static
/// method visible from the calling class, in every invoke-only callback builtin.
///
/// php resolves a callable array against the calling scope. The array form went to the runtime
/// callable table, which lists public methods only, so `preg_replace_callback(...,
/// [__CLASS__, 'helper'], ...)` failed with "callable array did not resolve to an invokable
/// target" (the shape `symfony/polyfill-mbstring` uses for title case), and the sort builtins
/// refused a callable array at compile time even for a public method. `title()` takes an
/// untyped subject, which routes through the gradual `preg_replace_callback` helper.
///
/// Oracle: `php 8.5.10`.
#[test]
fn test_class_string_callable_arrays_reach_scoped_static_methods() {
    let out = compile_and_run_with_regex(
        r#"<?php
final class Words {
    public static function run(string $s): void {
        $a = [3, 1, 2];
        usort($a, [__CLASS__, 'cmp']);
        echo implode(",", $a), "|";
        echo implode(",", array_map([self::class, 'dbl'], $a)), "|";
        echo implode(",", array_filter($a, [Words::class, 'odd'])), "|";
        echo preg_replace_callback('/\b\w/', [__CLASS__, 'up'], $s), "\n";
    }
    public static function title($s) {
        return preg_replace_callback('/\b\w/', [__CLASS__, 'up'], $s);
    }
    private static function cmp($x, $y) { return $x <=> $y; }
    private static function dbl($x) { return $x * 2; }
    private static function odd($x) { return $x % 2 === 1; }
    private static function up($m) { return strtoupper($m[0]); }
}
class Base {
    protected static function twice($x) { return $x * 2; }
}
class Child extends Base {
    public static function run(): void {
        echo implode(",", array_map([parent::class, 'twice'], [1, 2])), "\n";
    }
}
Words::run("hello world");
echo Words::title("foo bar"), "\n";
Child::run();
"#,
    );
    assert_eq!(out, "1,2,3|2,4,6|1,3|Hello World\nFoo Bar\n2,4\n");
}
