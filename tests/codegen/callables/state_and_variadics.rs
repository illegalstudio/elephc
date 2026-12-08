//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of callables state and variadics, including global read, global write, and global read write.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

// --- Global variables ---

/// Verifies that a `global $var` declaration inside a function reads the correct global value.
#[test]
fn test_global_read() {
    let out = compile_and_run(
        r#"<?php
$x = 10;
function test() {
    global $x;
    echo $x;
}
test();
"#,
    );
    assert_eq!(out, "10");
}

/// Verifies that a `global $var` declaration inside a function can write to a global variable.
#[test]
fn test_global_write() {
    let out = compile_and_run(
        r#"<?php
$y = 5;
function modify() {
    global $y;
    $y = 99;
}
modify();
echo $y;
"#,
    );
    assert_eq!(out, "99");
}

/// Verifies that a `global $var` declaration allows both reading and writing the global variable.
#[test]
fn test_global_read_write() {
    let out = compile_and_run(
        r#"<?php
$x = 10;
function test() {
    global $x;
    echo $x;
    $x = 20;
}
test();
echo $x;
"#,
    );
    assert_eq!(out, "1020");
}

/// Verifies that multiple comma-separated global variables can be declared in one statement.
#[test]
fn test_global_multiple_vars() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$b = 2;
function sum() {
    global $a, $b;
    echo $a + $b;
}
sum();
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies that global variables persist and are correctly mutated across multiple function calls.
#[test]
fn test_global_increment() {
    let out = compile_and_run(
        r#"<?php
$counter = 0;
function inc() {
    global $counter;
    $counter++;
}
inc();
inc();
inc();
echo $counter;
"#,
    );
    assert_eq!(out, "3");
}

// --- Static variables ---

/// Verifies that a static variable inside a function increments across multiple invocations.
#[test]
fn test_static_counter() {
    let out = compile_and_run(
        r#"<?php
function counter() {
    static $n = 0;
    $n++;
    echo $n;
}
counter();
counter();
counter();
"#,
    );
    assert_eq!(out, "123");
}

/// Multiple declarators in one `static` statement each keep their own storage.
#[test]
fn test_static_multiple_declarations() {
    let out = compile_and_run(
        r#"<?php
function counter() {
    static $a = 0, $b = 10;
    $a++;
    $b--;
    echo $a, ':', $b, ' ';
}
counter();
counter();
"#,
    );
    assert_eq!(out, "1:9 2:8 ");
}

/// Verifies that a static variable declared without an initializer defaults to null.
#[test]
fn test_static_without_initializer_defaults_to_null() {
    let out = compile_and_run(
        r#"<?php
function f() {
    static $x;
    var_dump($x);
}
f();
f();
"#,
    );
    assert_eq!(out, "NULL\nNULL\n");
}

/// Verifies that `static $x;` behaves identically to the explicit `static $x = null;` form.
#[test]
fn test_static_without_initializer_matches_explicit_null_form() {
    let implicit = compile_and_run(
        r#"<?php
function counter() {
    static $n;
    if ($n === null) {
        $n = 0;
    }
    $n++;
    echo $n;
}
counter();
counter();
counter();
"#,
    );
    let explicit = compile_and_run(
        r#"<?php
function counter() {
    static $n = null;
    if ($n === null) {
        $n = 0;
    }
    $n++;
    echo $n;
}
counter();
counter();
counter();
"#,
    );
    assert_eq!(implicit, explicit);
}

/// Verifies that a static variable inside a closure links and persists across calls.
#[test]
fn test_closure_static_local_preserves_value_across_calls() {
    let out = compile_and_run(
        r#"<?php
$f = function () {
    static $x = 0;
    echo ++$x;
};
$f();
$f();
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies that a static variable's value is preserved and updated correctly across calls.
#[test]
fn test_static_preserves_value() {
    let out = compile_and_run(
        r#"<?php
function acc() {
    static $total = 0;
    $total = $total + 10;
    return $total;
}
echo acc();
echo acc();
echo acc();
"#,
    );
    assert_eq!(out, "102030");
}

/// Verifies that two functions can each declare a static variable with the same name without interference.
#[test]
fn test_static_separate_functions() {
    let out = compile_and_run(
        r#"<?php
function a() {
    static $x = 0;
    $x++;
    echo $x;
}
function b() {
    static $x = 0;
    $x = $x + 10;
    echo $x;
}
a();
b();
a();
b();
"#,
    );
    assert_eq!(out, "110220");
}

// --- Pass by reference ---

/// Verifies that a `&$var` parameter increments the caller's variable in place.
#[test]
fn test_ref_increment() {
    let out = compile_and_run(
        r#"<?php
function increment(&$val) {
    $val++;
}
$x = 5;
increment($x);
echo $x;
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies that a `&$var` parameter can be assigned a new value and the caller sees the change.
#[test]
fn test_ref_assign() {
    let out = compile_and_run(
        r#"<?php
function set_value(&$v, $new_val) {
    $v = $new_val;
}
$x = 1;
set_value($x, 42);
echo $x;
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies direct reference assignment aliases reads from the source variable.
#[test]
fn test_reference_assignment_alias_reads_source() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$b =& $a;
echo $b;
"#,
    );
    assert_eq!(out, "1");
}

/// Verifies writes through a directly aliased variable update the original source.
#[test]
fn test_reference_assignment_alias_writes_through() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$b =& $a;
$b = 42;
echo $a;
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies writes to the original source remain visible through the alias.
#[test]
fn test_reference_assignment_source_write_visible_through_alias() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$b =& $a;
$a = 2;
echo $b;
"#,
    );
    assert_eq!(out, "2");
}

/// Verifies that a two-argument `&$a, &$b` swap function correctly swaps the caller's values.
#[test]
fn test_ref_swap() {
    let out = compile_and_run(
        r#"<?php
function swap(&$a, &$b) {
    $tmp = $a;
    $a = $b;
    $b = $tmp;
}
$p = 1;
$q = 2;
swap($p, $q);
echo $p . $q;
"#,
    );
    assert_eq!(out, "21");
}

/// Verifies that a `&$target` parameter with a regular by-value parameter works correctly.
#[test]
fn test_ref_mixed_params() {
    let out = compile_and_run(
        r#"<?php
function add_to(&$target, $amount) {
    $target = $target + $amount;
}
$x = 10;
add_to($x, 5);
echo $x;
"#,
    );
    assert_eq!(out, "15");
}

/// Verifies by-reference variadic function and method element assignments mutate caller variables.
#[test]
fn test_by_ref_variadic_function_and_method_element_writeback() {
    let out = compile_and_run(
        r#"<?php
function f(&...$items) {
    $items[0] = $items[0] . "-f";
    $items[1] = $items[1] . "-g";
}
class C {
    public function m(&...$items) {
        $items[0] = $items[0] . "-m";
        $items[1] = $items[1] . "-n";
    }
}
$a = "A";
$b = "B";
f($a, $b);
echo $a . ":" . $b . "|";
$c = "C";
$d = "D";
(new C())->m($c, $d);
echo $c . ":" . $d;
"#,
    );
    assert_eq!(out, "A-f:B-g|C-m:D-n");
}

/// By-reference variadic markers widen scalar caller locals before a positional or named write.
#[test]
fn test_by_ref_variadic_scalar_and_named_tail_writeback_use_boxed_storage() {
    let out = compile_and_run(
        r#"<?php
function replace(&...$items): void {
    $items[0] = "position";
    $items["named"] = "name";
}
function replaceWithCount(&...$items): void {
    func_num_args();
    $items[0] = "counted";
}
function replaceBoth(&...$items): void {
    $items[0] = "first";
    $items[1] = "second";
}
$position = 1;
$named = 2;
replace($position, named: $named);
echo $position . ":" . $named . "|";
$callable = replace(...);
$callablePosition = 3;
$callableNamed = 4;
$callable($callablePosition, named: $callableNamed);
echo $callablePosition . ":" . $callableNamed . "|";
$cuf = 5;
call_user_func($callable, $cuf);
echo $cuf . "|";
$counted = 6;
replaceWithCount($counted);
echo $counted . "|";
$repeated = 7;
replaceBoth($repeated, $repeated);
echo $repeated;
"#,
    );
    assert_eq!(out, "position:name|position:name|position|counted|second");
}

/// A by-reference parameter creates an undefined variable it receives, as PHP does.
#[test]
fn test_by_reference_parameter_creates_undefined_argument() {
    let out = compile_and_run(
        r#"<?php
function set_value(&$value): void { $value = 42; }
set_value($created);
echo $created;
"#,
    );
    assert_eq!(out, "42");
}

/// A by-reference callback parameter passed through `call_user_func()` reports PHP's warning
/// for every argument; a dynamic variable callee with a real variable stays silent.
#[test]
fn test_call_user_func_by_reference_parameter_warning() {
    let output = compile_and_run_capture(
        r#"<?php
function inspect(&$value): string { return "seen"; }
function run_dynamic(mixed $callback, mixed $value): string {
    return call_user_func($callback, (string) $value);
}
$x = 1;
$y = 2;
$callback = $argv[0] !== "" ? "inspect" : "strlen";
echo run_dynamic($callback, $x), "|", run_dynamic($callback, $y), "|";
$dynamic = "inspect";
echo $dynamic($x);
"#,
    );
    assert_eq!(output.stdout, "seen|seen|seen");
    let warning = "Warning: inspect(): Argument #1 ($value) must be passed by reference, value given";
    // php-src prefixes every displayed diagnostic with a newline, so ignore the blank lines
    // that separate the emitted messages when counting them.
    assert_eq!(
        output.stderr.lines().filter(|line| !line.is_empty()).count(),
        2,
        "stderr: {:?}",
        output.stderr
    );
    assert_eq!(output.stderr.matches(warning).count(), 2, "stderr: {:?}", output.stderr);
    assert!(
        output.stderr.lines().filter(|line| !line.is_empty()).all(|line| line.contains("test.php")),
        "by-reference warnings must name the source file: {:?}",
        output.stderr
    );
}

/// `call_user_func()` passes plain variables and reference cells by value.
#[test]
fn test_call_user_func_by_reference_parameter_passes_by_value() {
    let output = compile_and_run_capture(
        r#"<?php
function set_value(&$value): void { $value = 99; }
$plain = 1;
call_user_func('set_value', $plain);
echo $plain, "|";
$array = [1, 2];
$reference = &$array[1];
call_user_func('set_value', $reference);
echo $array[1], "|", $reference, "|";
$boxed = 3;
$arguments = [$boxed];
call_user_func_array('set_value', $arguments);
echo $boxed;
"#,
    );
    assert_eq!(output.stdout, "1|2|2|3");
    assert_eq!(
        output
            .stderr
            .matches("set_value(): Argument #1 ($value) must be passed by reference, value given")
            .count(),
        3,
        "stderr: {:?}",
        output.stderr
    );
}

/// `call_user_func()` accepts an array element or a plain reference alias for a by-reference
/// callback parameter. PHP warns and passes a by-value temporary, leaving the caller intact.
#[test]
fn test_call_user_func_by_reference_parameter_accepts_array_elements_and_aliases() {
    let output = compile_and_run_capture(
        r#"<?php
function set_value(&$value): void { $value = 42; }
$array = [1, 2];
call_user_func('set_value', $array[0]);
$local = 7;
$alias = &$local;
call_user_func('set_value', $alias);
echo $array[0], "|", $local, "|", $alias;
"#,
    );
    assert_eq!(output.stdout, "1|7|7");
    assert_eq!(
        output
            .stderr
            .matches("set_value(): Argument #1 ($value) must be passed by reference, value given")
            .count(),
        2,
        "stderr: {:?}",
        output.stderr
    );
}

/// Named `call_user_func()` arguments bind by value too: PHP warns and the caller is unchanged.
#[test]
fn test_call_user_func_named_by_reference_parameter_passes_by_value() {
    let output = compile_and_run_capture(
        r#"<?php
function set_value(&$value) { $value = 99; }
$x = 1;
call_user_func('set_value', value: $x);
echo $x;
"#,
    );
    assert_eq!(output.stdout, "1");
    assert_eq!(
        output.stderr.matches("set_value(): Argument #1 ($value) must be passed by reference, value given").count(),
        1,
        "stderr: {:?}",
        output.stderr
    );
}

/// Plain associative CUFA entries are by-value; an explicit `&$x` entry still binds the cell.
#[test]
fn test_call_user_func_array_assoc_arguments_follow_the_by_value_contract() {
    let output = compile_and_run_capture(
        r#"<?php
function set_value(&$value) { $value = 99; }
$x = 1;
call_user_func_array('set_value', ['value' => $x]);
echo $x, "|";
$y = 1;
call_user_func_array('set_value', ['value' => &$y]);
echo $y;
"#,
    );
    assert_eq!(output.stdout, "1|99");
    assert_eq!(
        output.stderr.matches("set_value(): Argument #1 ($value) must be passed by reference, value given").count(),
        1,
        "stderr: {:?}",
        output.stderr
    );
}

/// A literal argument to a by-reference callback warns and the call continues.
#[test]
fn test_call_user_func_literal_by_reference_parameter_warns_and_continues() {
    let output = compile_and_run_capture(
        r#"<?php
function bump(&$n) { $n = $n + 1; }
call_user_func("bump", 1);
echo "done";
"#,
    );
    assert_eq!(output.stdout, "done");
    assert!(
        output.stderr.contains("bump(): Argument #1 ($n) must be passed by reference, value given"),
        "stderr: {:?}",
        output.stderr
    );
}

/// Case-insensitive introspection does not change the by-value callback contract.
#[test]
fn test_call_user_func_case_insensitive_by_reference_parameter_warns() {
    let output = compile_and_run_capture(
        r#"<?php
function Bump(&$n) { $n = $n + 1; }
if (function_exists("BUMP") && is_callable("BUMP")) {
    call_user_func("BUMP", 1);
}
echo "done";
"#,
    );
    assert_eq!(output.stdout, "done");
    assert!(
        output.stderr.contains("must be passed by reference, value given"),
        "stderr: {:?}",
        output.stderr
    );
}

/// A first-class callable receives an array element by value: the caller's entry is unchanged.
#[test]
fn test_call_user_func_first_class_array_element_by_reference_passes_by_value() {
    let output = compile_and_run_capture(
        r#"<?php
function bump(mixed &$value): void { $value = 99; }
$f = bump(...);
$a = ["k" => 1];
call_user_func($f, $a["k"]);
echo $a["k"];
"#,
    );
    assert_eq!(output.stdout, "1");
    assert!(
        output.stderr.contains("bump(): Argument #1 ($value) must be passed by reference, value given"),
        "stderr: {:?}",
        output.stderr
    );
}

/// A closure by-reference warning uses PHP's `{closure:file:line}` display name.
#[test]
fn test_call_user_func_closure_by_reference_warning_uses_php_name() {
    let output = compile_and_run_capture(
        r#"<?php
$callback = $argc > 0 ? function (&$value): void {} : function ($value): void {};
function run_closure_warning(mixed $callback): void {
    $x = 1;
    call_user_func($callback, (string) $x);
}
run_closure_warning($callback);
"#,
    );
    assert!(
        output.stderr.contains("{closure:") && output.stderr.contains("test.php:"),
        "stderr: {:?}",
        output.stderr
    );
    assert!(
        !output.stderr.contains("__eir_closure"),
        "stderr: {:?}",
        output.stderr
    );
}

// --- Issue #1062: a by-reference variadic may retype the caller's variable -----------------
//
// `f(&...$items)` is the one by-reference form PHP's checker does not constrain: the callee
// writes through `$items[n]` with no declared type, so it may store a value of ANY type into
// a caller local that currently holds something else. The marker the caller pushes into the
// invoker argument array therefore has to point at storage wide enough for whatever comes
// back. Pointing it at the local's concrete storage is silent corruption rather than a
// diagnostic: a string written over an `I64` slot reads back as the string's pointer.
//
// The existing `test_by_ref_variadic_function_and_method_element_writeback` above covers the
// same-type case, which never exercises the widening. Each test here changes the type.

/// The archetypal shape from the issue: an `int` local replaced by a string.
#[test]
fn test_by_ref_variadic_write_retypes_an_int_local_to_a_string() {
    let out = compile_and_run(
        r#"<?php
function replace(&...$items): void { $items[0] = "position"; }
$p = 1;
replace($p);
var_dump($p);
"#,
    );
    assert_eq!(out, "string(8) \"position\"\n");
}

/// Every scalar and the array case in one call, so a fix that only widens far enough for
/// pointers still fails on `float` and `bool`, which are stored inline.
#[test]
fn test_by_ref_variadic_write_retypes_int_locals_to_every_value_kind() {
    let out = compile_and_run(
        r#"<?php
function retype(&...$items): void {
    $items[0] = "s";
    $items[1] = 2.5;
    $items[2] = true;
    $items[3] = [7, 8];
}
$a = 1;
$b = 1;
$c = 1;
$d = 1;
retype($a, $b, $c, $d);
var_dump($a, $b, $c, $d);
"#,
    );
    assert_eq!(
        out,
        "string(1) \"s\"\nfloat(2.5)\nbool(true)\narray(2) {\n  [0]=>\n  int(7)\n  [1]=>\n  int(8)\n}\n"
    );
}

/// The other direction: a string local narrowed to an `int`. Widening the slot is not enough
/// on its own -- the read back out of it has to go through the box too, or the integer is
/// returned as an empty string.
#[test]
fn test_by_ref_variadic_write_retypes_a_string_local_to_an_int() {
    let out = compile_and_run(
        r#"<?php
function narrow(&...$items): void { $items[0] = 42; }
$s = "text";
narrow($s);
var_dump($s);
"#,
    );
    assert_eq!(out, "int(42)\n");
}

/// A method and a closure reach the same marker through different callers.
#[test]
fn test_by_ref_variadic_retype_through_a_method_and_a_closure() {
    let out = compile_and_run(
        r#"<?php
class Store { public function put(&...$items): void { $items[0] = "kept"; } }
$p = 7;
(new Store())->put($p);
var_dump($p);
$q = 3;
$make = function (&...$items): void { $items[0] = "closed"; };
$make($q);
var_dump($q);
"#,
    );
    assert_eq!(out, "string(4) \"kept\"\nstring(6) \"closed\"\n");
}

/// The first-class-callable form, and the issue's own loop: fifty calls that each retype a
/// fresh `int` local, so a fix that works once but corrupts the slot for the next iteration
/// reports a count below fifty rather than passing.
#[test]
fn test_by_ref_variadic_retype_through_a_first_class_callable_and_a_loop() {
    let out = compile_and_run(
        r#"<?php
function replace(&...$items): void { $items[0] = "position"; }
$c = replace(...);
$p = 1;
$c($p);
var_dump($p);
$n = 0;
for ($i = 0; $i < 50; $i++) {
    $v = $i;
    replace($v);
    if ($v === "position") { $n++; }
}
echo $n, "\n";
"#,
    );
    assert_eq!(out, "string(8) \"position\"\n50\n");
}

// --- Variadic functions ---

// --- Variadic functions ---

/// Verifies a variadic function collects exactly three positional arguments into the rest array.
#[test]
fn test_variadic_sum() {
    let out = compile_and_run(
        r#"<?php
function sum(...$nums) {
    $total = 0;
    foreach ($nums as $n) {
        $total += $n;
    }
    return $total;
}
echo sum(1, 2, 3);
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies a variadic function collects exactly five positional arguments into the rest array.
#[test]
fn test_variadic_five_args() {
    let out = compile_and_run(
        r#"<?php
function sum(...$nums) {
    $total = 0;
    foreach ($nums as $n) {
        $total += $n;
    }
    return $total;
}
echo sum(1, 2, 3, 4, 5);
"#,
    );
    assert_eq!(out, "15");
}

/// Verifies that a variadic function can be called multiple times with different argument counts without interference.
#[test]
fn test_variadic_multiple_calls_same_function() {
    let out = compile_and_run(
        r#"<?php
function sum(...$nums) {
    $total = 0;
    foreach ($nums as $n) {
        $total += $n;
    }
    return $total;
}
echo sum(1, 2, 3);
echo ":";
echo sum(10, 20, 30, 40, 50);
"#,
    );
    assert_eq!(out, "6:150");
}

/// Verifies that a variadic function called with no arguments receives an empty rest array.
#[test]
fn test_variadic_empty() {
    let out = compile_and_run(
        r#"<?php
function sum(...$nums) {
    $total = 0;
    foreach ($nums as $n) {
        $total += $n;
    }
    return $total;
}
echo sum();
"#,
    );
    assert_eq!(out, "0");
}

/// Verifies that a variadic parameter follows regular positional parameters and collects remaining arguments.
#[test]
fn test_variadic_with_regular_params() {
    let out = compile_and_run(
        r#"<?php
function greet($greeting, ...$names) {
    foreach ($names as $name) {
        echo $greeting . " " . $name . "\n";
    }
}
greet("Hello", "Alice", "Bob");
"#,
    );
    assert_eq!(out, "Hello Alice\nHello Bob\n");
}

/// Verifies that `count()` works correctly on a variadic rest array with four elements.
#[test]
fn test_variadic_count() {
    let out = compile_and_run(
        r#"<?php
function num_args(...$args) {
    return count($args);
}
echo num_args(10, 20, 30, 40);
"#,
    );
    assert_eq!(out, "4");
}

/// Verifies that a variadic function returning the rest array allows accessing the single wrapped element.
#[test]
fn test_variadic_single_arg() {
    let out = compile_and_run(
        r#"<?php
function wrap(...$items) {
    return $items;
}
$arr = wrap(42);
echo $arr[0];
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies that a nested array passed to a variadic function preserves its element tag through json_encode.
#[test]
fn test_variadic_array_arg_preserves_runtime_element_tag() {
    let out = compile_and_run(
        r#"<?php
function wrap(...$items) {
    echo json_encode($items);
}
wrap([1, 2]);
"#,
    );
    assert_eq!(out, "[[1,2]]");
}

// --- Spread operator ---

/// Verifies that an array spread `...$args` in a function call unpacks correctly into a variadic callee.
#[test]
fn test_spread_in_function_call() {
    let out = compile_and_run(
        r#"<?php
function sum(...$nums) {
    $total = 0;
    foreach ($nums as $n) {
        $total += $n;
    }
    return $total;
}
$args = [10, 20, 30];
echo sum(...$args);
"#,
    );
    assert_eq!(out, "60");
}

/// Verifies that an array spread into a function with regular and variadic params fills regular params first and collects the remainder into the rest array.
#[test]
fn test_spread_in_variadic_function_fills_regular_params_first() {
    let out = compile_and_run(
        r#"<?php
function show($head, ...$rest) {
    echo "head=" . $head . ";";
    foreach ($rest as $value) {
        echo $value . ";";
    }
}
show(...[1, 2, 3]);
"#,
    );
    assert_eq!(out, "head=1;2;3;");
}

/// Verifies that two spread arrays in an array literal `[...$a, ...$b]` produce a flattened array of four elements.
#[test]
fn test_spread_in_array_literal() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2];
$b = [3, 4];
$c = [...$a, ...$b];
echo count($c);
"#,
    );
    assert_eq!(out, "4");
}

/// Verifies that two spread arrays in an array literal produce a flattened array whose elements iterate in correct order.
#[test]
fn test_spread_array_values() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2];
$b = [3, 4];
$c = [...$a, ...$b];
foreach ($c as $v) {
    echo $v;
}
"#,
    );
    assert_eq!(out, "1234");
}

/// Verifies that array spreads can be interleaved with literal elements in an array literal.
#[test]
fn test_spread_mixed_with_elements() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2];
$b = [5, 6];
$c = [...$a, 3, 4, ...$b];
echo count($c);
echo " ";
foreach ($c as $v) {
    echo $v;
}
"#,
    );
    assert_eq!(out, "6 123456");
}

/// Verifies that a single-array spread `[...$a]` produces an array equal in length to the source.
#[test]
fn test_spread_single_source() {
    let out = compile_and_run(
        r#"<?php
$a = [1, 2, 3];
$c = [...$a];
echo count($c);
"#,
    );
    assert_eq!(out, "3");
}

/// Regression for #354: spread of an associative array into a new array literal flattens its
/// string-keyed entries instead of inserting the source as a single nested value.
#[test]
fn test_spread_assoc_array() {
    let out = compile_and_run(r#"<?php
$a = ['x' => 1];
$b = [...$a];
foreach ($b as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#);
    assert_eq!(out, "[x:1]");
}

/// Regression for #354: spread reindexes integer-keyed source entries to fresh sequential keys
/// (matching PHP) while preserving string keys.
#[test]
fn test_spread_mixed_keys() {
    let out = compile_and_run(r#"<?php
$a = [10 => 'a', 'x' => 'b'];
$b = [...$a];
foreach ($b as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#);
    assert_eq!(out, "[0:a][x:b]");
}

/// Regression for #354: later spread operands overwrite earlier ones on string-key collision.
#[test]
fn test_spread_overwrite() {
    let out = compile_and_run(r#"<?php
$a = ['x' => 1, 'y' => 2];
$b = ['y' => 3, 'z' => 4];
$c = [...$a, ...$b];
foreach ($c as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#);
    assert_eq!(out, "[x:1][y:3][z:4]");
}

/// Regression for #354: spread of an indexed array into a new array literal stays on the indexed
/// storage path and preserves sequential integer keys.
#[test]
fn test_spread_indexed_array() {
    let out = compile_and_run(r#"<?php
$a = [1, 2, 3];
$b = [...$a];
foreach ($b as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#);
    assert_eq!(out, "[0:1][1:2][2:3]");
}

/// Regression for #354: a literal element before and after an associative spread continues the
/// automatic integer key sequence across the reindexed spread entries.
#[test]
fn test_spread_literal_interleaved_with_assoc() {
    let out = compile_and_run(r#"<?php
$a = ['y' => 1];
$b = ['w', ...$a, 'x'];
foreach ($b as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#);
    assert_eq!(out, "[0:w][y:1][1:x]");
}

/// Regression for #354: an indexed spread followed by an associative spread continues the
/// reindex counter across operands.
#[test]
fn test_spread_indexed_then_assoc() {
    let out = compile_and_run(r#"<?php
$a = [10, 20];
$b = ['x' => 1];
$c = [...$a, ...$b];
foreach ($c as $k => $v) { echo '[' . $k . ':' . $v . ']'; }
"#);
    assert_eq!(out, "[0:10][1:20][x:1]");
}

/// Verifies that a variadic function with a preceding regular parameter receives zero rest elements when called with exactly one argument.
#[test]
fn test_variadic_with_regular_and_no_extra() {
    let out = compile_and_run(
        r#"<?php
function prefix($pre, ...$items) {
    echo count($items);
}
prefix("x");
"#,
    );
    assert_eq!(out, "0");
}

// --- Typed variadics ---

/// Verifies a typed `int ...$nums` free-function variadic sums its arguments; the element type
/// is inferred from the passed integers.
#[test]
fn test_typed_variadic_int_sum() {
    let out = compile_and_run(
        r#"<?php
function sum(int ...$nums): int { return array_sum($nums); }
echo sum(1, 2, 3, 4);
"#,
    );
    assert_eq!(out, "10");
}

/// Verifies a typed `string ...$parts` variadic joins its string arguments.
#[test]
fn test_typed_variadic_string_join() {
    let out = compile_and_run(
        r#"<?php
function join_em(string ...$parts): string { return implode("-", $parts); }
echo join_em("a", "b", "c");
"#,
    );
    assert_eq!(out, "a-b-c");
}

/// Verifies a typed variadic following a regular parameter collects only the trailing arguments.
#[test]
fn test_typed_variadic_after_regular_param() {
    let out = compile_and_run(
        r#"<?php
function tag(string $t, string ...$items): string { return $t . ":" . implode(",", $items); }
echo tag("x", "a", "b");
"#,
    );
    assert_eq!(out, "x:a,b");
}

/// Verifies a typed variadic accepts zero trailing arguments.
#[test]
fn test_typed_variadic_empty() {
    let out = compile_and_run(
        r#"<?php
function sum(int ...$nums): int { return array_sum($nums); }
echo sum();
"#,
    );
    assert_eq!(out, "0");
}

/// Verifies a typed variadic on an instance method collects its arguments (counted to avoid the
/// pre-existing array_sum-over-mixed-array backend gap that affects all method/closure variadics).
#[test]
fn test_typed_variadic_method() {
    let out = compile_and_run(
        r#"<?php
class Calc {
    public function count_args(int ...$ns): int { return count($ns); }
}
echo (new Calc())->count_args(10, 20, 30);
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies an explicitly `mixed` method variadic remains heterogeneous across call sites
/// instead of being permanently specialized to the first call's element type.
#[test]
fn test_mixed_variadic_method_does_not_specialize_between_calls() {
    let out = compile_and_run(
        r#"<?php
class MixedVariadicCollector {
    public function count_args(mixed ...$args): int { return count($args); }
}
$collector = new MixedVariadicCollector();
echo $collector->count_args("first") . ":" . $collector->count_args([1, 2], 3.5);
"#,
    );
    assert_eq!(out, "1:2");
}

/// Verifies associative-array COW cloning retains receiver-bound callable
/// descriptors. Later insertions must not free descriptors already stored under
/// earlier keys when their source locals leave scope.
#[test]
fn test_assoc_array_cow_clone_retains_callable_descriptors() {
    let out = compile_and_run(
        r#"<?php
class CallableHashTarget {
    public function twice($value) { return $value * 2; }
    public function triple($value) { return $value * 3; }
    public function quadruple($value) { return $value * 4; }
}

$target = new CallableHashTarget();
$twice = $target->twice(...);
$callbacks = ["twice" => $twice];
$triple = $target->triple(...);
$callbacks["triple"] = $triple;
$quadruple = $target->quadruple(...);
$callbacks["quadruple"] = $quadruple;
unset($twice, $triple, $quadruple);
echo call_user_func_array($callbacks["twice"], [5]);
echo ":" . call_user_func_array($callbacks["triple"], [5]);
echo ":" . call_user_func_array($callbacks["quadruple"], [5]);
"#,
    );
    assert_eq!(out, "10:15:20");
}

/// Verifies a typed variadic on a closure collects its arguments.
#[test]
fn test_typed_variadic_closure() {
    let out = compile_and_run(
        r#"<?php
$f = function (int ...$xs): int { return count($xs); };
echo $f(5, 6, 7);
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies that array unpacking into a typed variadic works (`sum(...$a)`).
#[test]
fn test_typed_variadic_spread_argument() {
    let out = compile_and_run(
        r#"<?php
function sum(int ...$n): int { return array_sum($n); }
$a = [1, 2, 3];
echo sum(...$a);
"#,
    );
    assert_eq!(out, "6");
}

/// Verifies that a typed variadic collects correctly-typed positional arguments and runs
/// end-to-end, confirming the declared element type does not interfere with valid calls.
#[test]
fn test_typed_variadic_positional_arguments_run() {
    let out = compile_and_run(
        r#"<?php
function sum(int ...$n): int { return array_sum($n); }
echo sum(4, 5, 6);
"#,
    );
    assert_eq!(out, "15");
}

// --- First-class callables over registry builtins with variadic/optional signatures ---

/// Verifies `var_dump(...)` as a first-class callable exposes the registry's variadic
/// signature (`value, ...values`): the wrapper accepts multiple arguments and dumps
/// each independently in source order.
#[test]
fn test_first_class_callable_var_dump_variadic() {
    let out = compile_and_run(
        r#"<?php
$dump = var_dump(...);
$dump(1, "a");
"#,
    );
    assert_eq!(out, "int(1)\nstring(1) \"a\"\n");
}

/// Verifies `print_r(...)` as a first-class callable exposes the optional `$return`
/// flag from the registry signature. Through the wrapper the flag is a runtime
/// parameter, so the call takes the runtime-selected mode path and returns the
/// rendered string (boxed Mixed) without echoing.
#[test]
fn test_first_class_callable_print_r_return_flag() {
    let out = compile_and_run(
        r#"<?php
$render = print_r(...);
$r = $render("hi", true);
echo "|$r";
"#,
    );
    assert_eq!(out, "|hi");
}

/// Verifies `print_r(...)` as a first-class callable defaults the `$return` flag to
/// `false` when called with one argument: the value is echoed and the wrapper
/// returns true.
#[test]
fn test_first_class_callable_print_r_echo_default() {
    let out = compile_and_run(
        r#"<?php
$render = print_r(...);
$ok = $render(42);
echo "|";
echo $ok ? "yes" : "no";
"#,
    );
    assert_eq!(out, "42|yes");
}

/// An untyped method variadic that a first-class callable promotes to the mixed collector stays
/// mixed when a direct call later passes only strings. The direct string call used to narrow the
/// collector back to `array<string>` while the callable path still stored mixed values into it,
/// and the program aborted with "heap memory exhausted".
#[test]
fn test_promoted_method_variadic_is_not_narrowed_back_by_a_string_call() {
    let out = compile_and_run(
        r#"<?php
class Req {
    public function is(...$patterns) {
        foreach ($patterns as $p) { echo gettype($p), ":", is_array($p) ? json_encode($p) : $p, " "; }
        return count($patterns);
    }
}
class Mw {
    public function check(Req $r) {
        $f = $r->is(...);
        return $f("api/x", [1, 2], 3);
    }
}
echo (new Req())->is('api/*'), "\n";
echo (new Mw())->check(new Req()), "\n";
"#,
    );
    assert_eq!(out, "string:api/* 1\nstring:api/x array:[1,2] integer:3 3\n");
}

/// A by-reference variadic slot holds a marker to the caller's variable, and only a value
/// boxed by the write itself was checked for one. A Mixed operand (a call's `mixed` result)
/// went straight to the runtime setter and overwrote the marker, so the caller never saw the
/// write: `$flag` stayed `false` and `$found` stayed `null`. This is the shape hosted
/// extensions use to write their optional by-reference parameters back.
#[test]
fn test_mixed_result_written_into_a_by_ref_variadic_reaches_the_caller() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rebuild(int $n): mixed {
    return $n > 100;
}
function inc(int $n, mixed &...$rest): int {
    if (array_key_exists(0, $rest)) {
        $rest[0] = rebuild($n);
    }
    return $n + 1;
}
$flag = false;
echo inc(41, $flag), " ", var_export($flag, true), "\n";
echo inc(500, $flag), " ", var_export($flag, true), "\n";
$found = null;
echo inc(500, $found), " ", var_export($found, true), "\n";
"#,
    );
    assert!(out.success, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "42 false\n501 true\n501 true\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Named arguments to a by-reference variadic travel in a hash, and the call hands the
/// callee an `array<mixed>` reference cell for it. The cell only retained a container of
/// the very same shape, so the hash went in unretained: releasing the cell and then the
/// argument freed it twice on every `f(name: $v)`, whether or not the callee wrote back.
#[test]
fn test_named_argument_into_a_by_ref_variadic_releases_its_container_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rebuild(int $n): mixed {
    return $n > 100;
}
function inc(int $n, mixed &...$rest): int {
    if (array_key_exists("success", $rest)) {
        $rest["success"] = rebuild($n);
    }
    return $n + 1;
}
function touch_only(mixed &...$rest): int {
    return count($rest);
}
$total = 0;
for ($i = 0; $i < 20; $i++) {
    $named = false;
    $total += inc(500, success: $named) + ($named ? 1 : 0);
    $other = 1;
    $total += touch_only(x: $other);
}
echo $total, "\n";
"#,
    );
    assert!(out.success, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "10060\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies conditional `global` declarations bind their local only on the executed path,
/// while unconditional leading declarations keep their direct alias fast path.
#[test]
fn test_conditional_global_binding_follows_control_flow() {
    let out = compile_and_run(
        r#"<?php
class A { function m(){ echo "A\n"; } }
class B { function m(){ echo "B\n"; } }
$i = $GLOBALS['missing'] ?? new A();
function f($flag) { if ($flag) { global $i; } else { $i = new B(); } }
f(false); $i->m();
f(true); $i->m();
function write_global($flag) { if ($flag) { global $i; $i = new B(); } }
write_global(true); $i->m();
function late_global() { $i = new A(); echo "local:", get_class($i), "\n"; global $i; $i = new B(); }
late_global(); $i->m();
function loop_global() { for ($k = 0; $k < 2; $k++) { if ($k === 1) { global $i; $i = new A(); } } }
loop_global(); $i->m();
"#,
    );
    assert_eq!(out, "A\nA\nB\nlocal:A\nB\nA\n");
}

/// Verifies property-default closures count as global-storage writers during lowering.
#[test]
fn test_global_property_default_closure_writes_storage() {
    let out = compile_and_run(
        r#"<?php
$g = 0;
class C {
    public $p = (static function () { global $g; $g = 42; });
}
$c = new C();
$f = $c->p;
$f();
echo $g, "\n";
"#,
    );
    assert_eq!(out, "42\n");
}


/// Delayed `global` rebinds a local already holding another ReflectionFunction target.
#[test]
fn test_delayed_global_reflection_target_follows_rebinding() {
    let out = compile_and_run(
        r#"<?php
function right(): string { return "right"; }
function left(): string { return "left"; }
function join_right(string $a, string $b): string { return $a . $b; }
function join_wrong(string $a, string $b): string { return "wrong"; }
$r = new ReflectionFunction("right");
function demo(): void {
    $r = new ReflectionFunction("left");
    global $r;
    echo $r->invoke(), "\n";
}
demo();
$r = new ReflectionFunction("join_right");
function demoArgs(): void {
    $r = new ReflectionFunction("join_wrong");
    global $r;
    echo $r->invokeArgs(["a", "b"]), ":", $r->invokeArgs(args: ["c", "d"]), "\n";
}
demoArgs();
$r = new ReflectionFunction("right");
function conditional(bool $flag): void {
    $r = new ReflectionFunction("left");
    if ($flag) { global $r; }
    echo $r->invoke(), "\n";
}
conditional(true);
conditional(false);
"#,
    );
    assert_eq!(out, "right\nab:cd\nright\nleft\n");
}

/// `get_class_vars()` keeps a declaration-only class's property defaults.
#[test]
fn test_get_class_vars_keeps_property_defaults() {
    let out = compile_and_run(
        r#"<?php
class C { public int $x = 42; }
var_dump(get_class_vars('C')['x']);
"#,
    );
    assert_eq!(out, "int(42)\n");
}

/// An emitted interface-required method keeps the bodies of functions its body calls.
#[test]
fn test_interface_emission_keeps_helper_function_body() {
    let out = compile_and_run(
        r#"<?php
function answer(): int { return 42; }
interface I { public function run(): int; }
class C implements I { public function run(): int { return answer(); } }
function invoke(I $value): int { return $value->run(); }
echo invoke(new C()), "\n";
"#,
    );
    assert_eq!(out, "42\n");
}

/// Conditional and delayed `global` declarations auto-vivify arrays for append and keyed
/// writes on both the local fallback path and the executed global-binding path.
#[test]
fn test_conditional_global_array_writes_auto_vivify() {
    let output = compile_and_run_capture(
        r#"<?php
function append_conditional($flag) {
    if ($flag) { global $g; }
    $g[] = 1;
    echo array_key_exists('g', $GLOBALS) ? 'global:' : 'local:', count($g), ':', $g[0], "\n";
}
function keyed_conditional($flag, $key) {
    if ($flag) { global $h; }
    $h[$key] = 2;
    echo array_key_exists('h', $GLOBALS) ? 'global:' : 'local:', $h[$key], "\n";
}
append_conditional(false);
append_conditional(true);
keyed_conditional(false, 'k');
keyed_conditional(true, 'k');
function read_globals() {
    global $g, $h;
    echo count($g), ':', $g[0], ':', $h['k'], "\n";
}
read_globals();
$pre = [0];
function append_pre($flag) {
    if ($flag) { global $pre; }
    $pre[] = 1;
}
append_pre(true);
echo implode(',', $pre), "\n";
"#,
    );
    assert_eq!(
        output.stdout,
        "local:1:1\nglobal:1:1\nlocal:2\nglobal:2\n1:1:2\n0,1\n",
        "stderr: {}",
        output.stderr
    );
    assert!(
        !output.stderr.contains("Warning: Undefined variable"),
        "stderr: {}",
        output.stderr
    );
}

/// A conditional global read before its declaration warns like PHP and returns null.
#[test]
fn test_conditional_global_read_warns_when_unbound() {
    let output = compile_and_run_capture(
        r#"<?php
function f($flag) {
    if ($flag) { global $x; }
    var_dump($x);
}
f(false);
function g($flag) {
    if ($flag) { global $y; }
    $y = 1;
    unset($y);
    var_dump($y);
}
g(true);
"#,
    );
    assert_eq!(output.stdout, "NULL\nNULL\n", "stderr: {}", output.stderr);
    let warnings = output.stderr.matches("Warning: Undefined variable $").count();
    assert!(warnings >= 2, "stderr: {}", output.stderr);
    assert!(output.stderr.contains("Undefined variable $x"), "stderr: {}", output.stderr);
    assert!(output.stderr.contains("Undefined variable $y"), "stderr: {}", output.stderr);
}

/// Conditional `global` read-modify-write increments warn when the declaration never bound
/// the local, while an executed declaration still mutates the shared global.
#[test]
fn test_conditional_global_increment_decrement_warn_when_unbound() {
    let output = compile_and_run_capture(
        r#"<?php
function post($flag) {
    if ($flag) { global $y; }
    $y++;
    $y--;
    var_dump($y);
}
function pre($flag) {
    if ($flag) { global $z; }
    var_dump(++$z);
    var_dump(--$z);
}
function bound($flag) {
    if ($flag) { global $w; }
    $w++;
    var_dump($w);
}
post(false);
pre(false);
$w = 10;
bound(true);
echo "w=$w
";
"#,
    );
    assert_eq!(
        output.stdout,
        "int(0)\nint(1)\nint(0)\nint(11)\nw=11\n",
        "stderr: {}",
        output.stderr
    );
    assert!(output.stderr.contains("Undefined variable $y"), "stderr: {}", output.stderr);
    assert!(output.stderr.contains("Undefined variable $z"), "stderr: {}", output.stderr);
    assert!(!output.stderr.contains("Undefined variable $w"), "stderr: {}", output.stderr);
}

/// `unset($x); $x--;` on a conditional global warns once and leaves the local defined as null,
/// matching PHP's warning stream on the following read.
#[test]
fn test_conditional_global_unset_decrement_warns_once() {
    let output = compile_and_run_capture(
        r#"<?php
function f(bool $flag): void {
    if ($flag) { global $x; }
    unset($x);
    $x--;
    var_dump($x);
}
f(true);
"#,
    );
    assert_eq!(output.stdout, "NULL
", "stderr: {}", output.stderr);
    let warnings = output.stderr.matches("Warning: Undefined variable $x").count();
    assert_eq!(warnings, 1, "stderr: {}", output.stderr);
    assert!(output.stderr.contains("Decrement on type null has no effect"), "stderr: {}", output.stderr);
}

/// A `$GLOBALS` write defines the global symbol but does not bind a conditional local that
/// never executed `global`, while an executed declaration shares the written value (PHP).
#[test]
fn test_conditional_global_globals_write_keeps_local_binding() {
    let output = compile_and_run_capture(
        r#"<?php
function f($flag) {
    if ($flag) { global $x; }
    $GLOBALS['x'] = 5;
    var_dump($x);
    var_dump($GLOBALS['x'] ?? "missing");
}
echo "f false:\n"; f(false);
echo "f true:\n"; f(true);
function g($flag) {
    if ($flag) { global $y; }
    unset($GLOBALS['y']);
    var_dump($y);
}
echo "g false:\n"; g(false);
echo "g true:\n"; g(true);
"#,
    );
    assert_eq!(
        output.stdout,
        "f false:\nNULL\nint(5)\nf true:\nint(5)\nint(5)\ng false:\nNULL\ng true:\nNULL\n",
        "stderr: {}",
        output.stderr
    );
    let warnings = output.stderr.matches("Warning: Undefined variable $").count();
    assert_eq!(warnings, 2, "stderr: {}", output.stderr);
    assert!(output.stderr.contains("Undefined variable $x"), "stderr: {}", output.stderr);
    assert!(output.stderr.contains("Undefined variable $y"), "stderr: {}", output.stderr);
}

/// Reference-bound ReflectionFunction receivers keep dynamic target dispatch while ordinary
/// classes bound through a reference keep their normal invoke/invokeArgs dispatch.
#[test]
fn test_reference_bound_reflection_function_invoke_dispatch() {
    let out = compile_and_run(
        r#"<?php
function right(): string { return "right"; }
function join_left(string $a, string $b): string { return "left:" . $a . $b; }
class C {
    public function invoke(string $a = "x", string $b = "y"): string { return $a . $b; }
    public function invokeArgs(string $a, string $b): string { return $a . $b; }
}
$r = new ReflectionFunction("right");
$a =& $r;
echo $a->invoke(), ":";
$a = new ReflectionFunction("join_left");
echo $a->invokeArgs(["a", "b"]), ":", $r->invokeArgs(["c", "d"]), ":";
$c = new C();
$alias =& $c;
echo $alias->invoke("x", "y"), ":", $alias->invokeArgs("p", "q"), "\n";
"#,
    );
    assert_eq!(out, "right:left:ab:left:cd:xy:pq\n");
}

/// A dynamic spread passed to ReflectionFunction::invokeArgs still reaches the documented
/// unsupported lowering fatal instead of silently returning null.
#[test]
fn test_reflection_function_invoke_args_dynamic_spread_is_unsupported_fatal() {
    let out = compile_and_run_capture(
        r#"<?php
echo "before:";
$args = [["abc"]];
$ref = new ReflectionFunction("strlen");
echo $ref->invokeArgs(...$args);
"#,
    );
    assert!(!out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let combined = format!("{}{}", out.stdout, out.stderr);
    assert!(
        combined.contains(
            "Fatal error: unsupported ReflectionFunction::invokeArgs() target or argument forwarding"
        ),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
}

/// Ordinary classes with invoke()/invokeArgs() methods keep normal method dispatch, including
/// dynamic spread arguments; reflection fallback is limited to ReflectionFunction receivers.
#[test]
fn test_ordinary_invoke_methods_keep_normal_dispatch() {
    let out = compile_and_run(
        r#"<?php
class C {
    public function invoke(string $a = "x", string $b = "y"): string { return $a . $b; }
    public function invokeArgs(string $a, string $b): string { return $a . $b; }
    public function sum(int ...$values): int { return array_sum($values); }
}
$args = ["1", "2"];
$c = new C();
$rf = new ReflectionFunction("strlen");
$rf = new C();
echo (new C())->invoke(), "|", $c->invoke(...$args), "|", $c->invokeArgs(...$args), "|", (new C())->sum(...[1, 2, 3]), "|", $rf->invoke(), "\n";
"#,
    );
    assert_eq!(out, "xy|12|12|6|xy\n");
}

/// Ordinary invoke()/invokeArgs() dispatch stays intact through array, `$GLOBALS` and typed
/// property receivers, including named variadic arguments.
#[test]
fn test_ordinary_invoke_methods_mixed_receivers_keep_normal_dispatch() {
    let out = compile_and_run(
        r#"<?php
class C {
    public function invoke(string $a = "x", string $b = "y"): string { return "I" . $a . $b; }
    public function invokeArgs(array $args = []): string { return "A" . count($args); }
}
class Holder { public C $c; public function __construct() { $this->c = new C(); } }
$refs = [new C()];
$GLOBALS['obj'] = new C();
$holder = new Holder();
echo $refs[0]->invokeArgs(args: [1, 2]), "|", $GLOBALS['obj']->invoke("x"), "|", $holder->c->invokeArgs(args: [3]), "\n";
"#,
    );
    assert_eq!(out, "A2|Ixy|A1\n");
}

/// A computed get_class_vars() target keeps every class's property default through pruning.
#[test]
fn test_get_class_vars_computed_target_keeps_property_defaults() {
    let out = compile_and_run(
        r#"<?php
class C { public int $x = 42; }
class D { public int $y = 7; }
function target(): string { return "C"; }
var_dump(get_class_vars(target())["x"]);
$name = $argc > 0 ? "C" : "D";
var_dump(get_class_vars($name)["x"]);
"#,
    );
    assert_eq!(out, "int(42)\nint(42)\n");
}

/// `unset($GLOBALS['name'])` removes the program-global binding but a bound local keeps its
/// current value, both for conditional/delayed globals and unconditional `global` aliases.
#[test]
fn test_global_unset_retains_bound_local_value() {
    let out = compile_and_run(
        r#"<?php
function h($flag) {
    if ($flag) { global $y; }
    $y = 1;
    unset($GLOBALS['y']);
    var_dump($y);
    var_dump(isset($GLOBALS['y']));
}
h(true);
h(false);
function u() {
    global $z;
    $z = 2;
    unset($GLOBALS['z']);
    var_dump($z);
    var_dump(isset($GLOBALS['z']));
}
u();
"#,
    );
    assert_eq!(
        out,
        "int(1)\nbool(false)\nint(1)\nbool(false)\nint(2)\nbool(false)\n"
    );
}
