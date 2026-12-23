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

/// Verifies that a function static reaches an opaquely dispatched closure from its persistent
/// storage, whichever of the closure assignment and the `static` declaration comes first.
///
/// A `static` declaration after the closure assignment discards the closure's compile-time
/// identity, so the call goes through the descriptor invoker with a reference marker. The marker
/// used to hold the address of the static's never-written frame word, which crashed.
#[test]
fn test_static_local_argument_of_opaque_closure_call_in_both_declaration_orders() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function closure_first(int $n) {
    $c = function(?string $a, mixed $b) { return json_encode([$a, $b]); };
    static $x;
    $x = mk($n);
    return $c($x, 1);
}
function static_first(int $n) {
    static $x;
    $x = mk($n);
    $c = function(?string $a, mixed $b) { return json_encode([$a, $b]); };
    return $c($x, 1);
}
echo closure_first($argc), closure_first($argc + 1), "\n";
echo static_first($argc), static_first($argc + 1), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[\"12\",1][\"1212\",1]\n[\"12\",1][\"1212\",1]\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that a by-reference parameter of an opaquely dispatched closure writes the function
/// static itself, so scalar, string and boxed values all persist into the next call.
#[test]
fn test_static_local_by_reference_argument_of_opaque_closure_call_persists() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function count_up(callable $c) { static $x = 0; $c($x); return $x; }
function extend() {
    $c = function(string &$a) { $a .= "z"; };
    static $s = "a";
    $c($s);
    return $s;
}
function prefix(int $n) {
    $c = function(mixed &$a) { $a = "q" . $a; };
    static $x;
    if ($x === null) { $x = $n > 0 ? str_repeat("12", $n) : $n; }
    $c($x);
    return $x;
}
$add = function(int &$a) { $a += 2; };
echo count_up($add), count_up($add), "\n";
echo extend(), "|", extend(), "\n";
echo prefix($argc), "|", prefix($argc), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "24\naz|azz\nq12|qq12\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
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

/// Compiles and runs one program under heap debugging, asserting its output and a clean heap.
fn assert_clean_reference_program(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// Verifies that a `global` argument of an opaque closure call passes the global's value, both
/// for a value parameter and for a by-reference one that writes it back.
#[test]
fn test_global_argument_of_opaque_closure_call() {
    assert_clean_reference_program(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function go(int $n): string {
    global $g;
    $c = function (?string $a, mixed $b) { return json_encode([$a, $b]); };
    static $z;
    $g = mk($n);
    return $c($g, 1);
}
function show(): void { global $m; echo $m; }
echo go($argc), go($argc + 1);
$h = [function (mixed &$a) { $a = $a . "q"; }];
$m = mk($argc);
$h[0]($m);
show();
echo $m;
"#,
        "[\"12\",1][\"1212\",1]12q12q",
    );
}

/// Verifies that a static bound by reference keeps what the alias, the parameter, the capture
/// or the array element wrote, on later calls too.
#[test]
fn test_static_bound_by_reference_persists_across_calls() {
    assert_clean_reference_program(
        r#"<?php
function mk(int $n): mixed { return $n > 0 ? str_repeat("12", $n) : $n; }
function inc(int &$a): void { $a += 2; }
function param(): int { static $x = 0; inc($x); return $x; }
function alias(): int { static $x = 0; $r = &$x; $r += 2; return $x; }
function capture(): string {
    static $x = "a";
    $f = function () use (&$x) { $x .= "z"; };
    $f();
    return $x;
}
function element(): int { static $x = 0; $x++; $a = [&$x]; $a[0] += 10; $x++; return $x; }
function spread(int $n): string {
    static $x;
    $x = mk($n);
    return call_user_func_array(function (...$a) { return json_encode($a); }, [&$x, 1]);
}
echo param(), param(), "|", alias(), alias(), "|", capture(), capture(), "|";
echo element(), ",", element(), "|", spread($argc), spread($argc);
"#,
        "24|24|azazz|12,24|[\"12\",1][\"12\",1]",
    );
}

/// Verifies the binding itself: it survives loops, recursion, exceptions and generators, a
/// closure that outlives the call shares it, and `unset()` or a new `=&` only detaches the name.
#[test]
fn test_static_reference_binding_lifetime() {
    assert_clean_reference_program(
        r#"<?php
function inc(int &$a): void { $a += 2; }
function odd(int &$a): void { $a++; if ($a % 2) { throw new Exception("e$a"); } }
function loop(): int { for ($i = 0; $i < 3; $i++) { static $x = 0; inc($x); } return $x; }
function rec(int $d): int { static $x = 0; inc($x); if ($d > 0) { rec($d - 1); } return $x; }
function thrown(): string {
    static $x = 0;
    try { odd($x); } catch (Exception $e) { return $e->getMessage(); }
    return (string) $x;
}
function gen() { static $x = 0; inc($x); yield $x; inc($x); yield $x; }
function escape() {
    static $x = ["c" => 0];
    return function () use (&$x) { return ++$x["c"]; };
}
function detach(): string {
    static $x = 0;
    inc($x);
    $seen = $x;
    unset($x);
    return $seen . (isset($x) ? "y" : "n");
}
function rebind(): int { static $x = 0; $y = 7; inc($x); $x = &$y; $x++; return $y; }
echo loop(), ",", loop(), "|", rec(3), ",", rec(0), "|";
echo thrown(), thrown(), thrown(), "|";
foreach (gen() as $v) { echo $v; }
foreach (gen() as $v) { echo $v; }
$a = escape();
$b = escape();
echo "|", $a(), $b(), $a(), "|", detach(), detach(), "|", rebind(), rebind();
"#,
        "6,12|8,10|e12e3|2468|123|2n4n|88",
    );
}

/// Verifies that mutating builtins work on a static array, including when a later write in the
/// same body needs another element type than the initializer's.
#[test]
fn test_static_array_mutated_by_reference_builtins() {
    assert_clean_reference_program(
        r#"<?php
function sorted(int $n): string { static $x = ["b", "a"]; sort($x); $x[] = $n; return json_encode($x); }
function shifted(int $n): string { static $x = ["b", "a"]; array_shift($x); $x["k"] = $n; return json_encode($x); }
function pushed(int $n): string { static $x = []; array_push($x, $n); return json_encode($x); }
echo sorted($argc), sorted($argc), "|", shifted($argc), shifted($argc), "|";
echo pushed($argc), pushed($argc);
"#,
        "[\"a\",\"b\",1][1,\"a\",\"b\",1]|{\"0\":\"a\",\"k\":1}{\"k\":1}|[1][1,1]",
    );
}

/// Verifies that a static whose cell must be both a raw `int` for the callee and a boxed value
/// for an array element is refused at compile time instead of printing a wrong value.
#[test]
fn test_static_reference_with_conflicting_payloads_is_refused() {
    let error = compile_cli_file_with_flags_expect_failure(
        r#"<?php
function inc(int &$a): void { $a += 2; }
function go(): int { static $x = 0; $a = [&$x]; inc($x); return $x; }
echo go();
"#,
        &[],
    );
    assert!(
        error.contains("Static $x cannot be bound to a typed by-reference parameter here"),
        "{error}"
    );
}

/// Verifies that a static whose value changes type is read with its current type on the next
/// call, wherever the retyping store is and whatever reads or returns the value.
#[test]
fn test_static_keeps_type_changed_by_a_store() {
    assert_clean_reference_program(
        r#"<?php
function add() { static $x = 0; $x += 1.5; return $x; }
echo add(), ",", add(), ",", add(), "|";
function before() { static $x = 0; $old = $x; $x += 1.5; return $old; }
echo before(), ",", before(), "|";
function halve() { static $x = 1; $old = $x * 2; $x /= 4; return $old; }
echo halve(), ",", halve(), "|";
function over() { static $x = PHP_INT_MAX; $old = $x; $x++; return $old; }
var_dump(is_float(over()), is_float(over()));
function toInt() { static $x = 1.0; $old = $x; $x = 2; return $old; }
var_dump(toInt(), toInt());
function gone() { static $x = 0; $old = $x; $x = null; return $old; }
echo json_encode([gone(), gone()]);
function set() { static $x = null; $old = $x; $x = 5; return $old; }
echo json_encode([set(), set()]);
function text(int $n) { static $x = 0; if ($n > 1) $x = "big"; return $x; }
echo text($argc), text($argc + 1), text($argc), "|";
function flag() { static $x = false; if (!$x) { $x = strlen("abc"); } return $x; }
echo flag(), flag(), "|";
function loop() { for ($i = 0; $i < 2; $i++) { static $x = 0; $x += 0.5; } return $x; }
echo loop(), ",", loop(), "|";
class K {
    function m() { static $x = 1; $x /= 2; return $x; }
    static function s() { static $x = "a"; $x = strlen($x); return $x; }
}
$k = new K;
echo $k->m(), ",", $k->m(), ",", K::s(), K::s(), "|";
$c = function () { static $x = 1; $x *= 1.5; return $x; };
echo $c(), ",", $c(), "|";
function eachq() { static $x = 1; $old = $x; foreach (["p", "q"] as $x) {} return $old; }
echo each_twice(), "|";
function each_twice() { return eachq() . eachq(); }
function listed() { static $x = 1; $old = $x; [$x, $y] = ["a", "b"]; return $old . $y; }
echo listed(), listed();
"#,
        "1.5,3,4.5|0,1.5|2,0.5|bool(false)\nbool(true)\nfloat(1)\nint(2)\n[0,null][null,5]\
         0bigbig|33|1,2|0.5,0.25,11|1.5,2.25|1q|1bab",
    );
}

/// Verifies that arrays and objects replacing a static's value, and writes into them, persist.
#[test]
fn test_static_retyped_to_containers_and_objects() {
    assert_clean_reference_program(
        r#"<?php
function nest() { static $x = 0; $x = [$x]; return json_encode($x); }
echo nest(), nest(), "|";
function push() { static $x = ["a"]; $old = $x; $x[] = 2; return $old; }
echo json_encode(push()), json_encode(push()), "|";
function keyed() { static $x = [1]; $x["k"] = "v"; return json_encode($x); }
echo key_twice(), "|";
function key_twice() { return keyed() . keyed(); }
function refill() { static $x = []; $x = [1, 2]; $x[] = 3; $x[0] = 9; return json_encode($x); }
echo refill(), refill(), "|";
function lazy() { static $x = null; if ($x === null) { $x = [3, 1, 2]; sort($x); } $x[] = 5; return json_encode($x); }
echo lazy(), lazy(), "|";
class A { public int $v = 1; function hi() { return $this->v++; } }
class B extends A { function hi() { return 10 + $this->v; } }
function single(): A { static $x = null; $x ??= new A(); return $x; }
echo single()->hi(), single()->hi(), "|";
function other(): A { static $x = null; if (!$x) { $x = new A(); } return $x; }
echo other()->hi(), other()->hi(), "|";
function swap() { static $x = new A(); $r = $x->hi(); if ($r === 2) { $x = new B(); } return $r; }
echo swap(), swap(), swap(), "|";
function drop() { static $x = new A(); $r = $x === null ? "nil" : $x->hi(); $x = null; return $r; }
echo drop(), drop();
"#,
        "[0][[0]]|[\"a\"][\"a\",2]|{\"0\":1,\"k\":\"v\"}{\"0\":1,\"k\":\"v\"}|[9,2,3][9,2,3]|\
         [1,2,3,5][1,2,3,5,5]|12|12|1211|1nil",
    );
}

/// Verifies that `unset` ends a static's binding without changing the value the next call reads.
#[test]
fn test_unset_static_keeps_its_value() {
    assert_clean_reference_program(
        r#"<?php
function plain() { static $x = 5; $o = $x; unset($x); return $o; }
echo plain(), plain(), "|";
function counted() { static $x = 5; $x++; $o = $x; unset($x); return $o; }
echo counted(), counted(), "|";
function reused() { static $x = 5; $o = $x; unset($x); $x = "q"; return $o . $x; }
echo reused(), reused();
"#,
        "55|67|5q5q",
    );
}

/// Verifies that a typed `int &` parameter keeps working on a static that arithmetic also writes.
#[test]
fn test_static_arithmetic_with_typed_reference_parameter() {
    assert_clean_reference_program(
        r#"<?php
function inc(int &$a): void { $a += 2; }
function step() { static $x = 0; inc($x); $x++; return $x; }
echo step(), step(), "|";
function twice() { static $x = 0; inc($x); $x = $x * 2; $y = $x; return $y; }
echo twice(), twice(), "|";
function away() { static $x = 0; $y = 7; inc($x); $x = &$y; $x++; return $y; }
echo away(), away();
"#,
        "36|412|88",
    );
}

/// Verifies that arrays cached in a static, or replacing its value, can be returned as `array`,
/// and that any other value read from such a static raises PHP's `TypeError` there.
#[test]
fn test_static_caches_return_declared_arrays() {
    assert_clean_reference_program(
        r#"<?php
function pairs(string $k): array {
    static $memo = [];
    if (!isset($memo[$k])) { $memo[$k] = [1.5, 2.5]; }
    return $memo[$k];
}
echo implode(",", pairs("p")), "|", implode(",", pairs("p")), "|";
function lists(int $k): array {
    static $memo = [[0]];
    $memo[$k] ??= ["s" . $k];
    $found = $memo[$k];
    return $found;
}
echo implode(",", lists(0)), implode(",", lists(1)), implode(",", lists(1)), "|";
function lazy(): array { static $c = null; $c ??= ["a" => 1]; return $c; }
echo lazy()["a"], lazy()["a"], "|";
function before(): ?array { static $c = null; $old = $c; $c = [1, 2]; return $old; }
echo json_encode([before(), before()]), "|";
class Cache {
    static function get(string $k): array {
        static $m = null;
        if ($m === null) { $m = []; }
        if (!isset($m[$k])) { $m[$k] = [$k, strlen($k)]; }
        return $m[$k];
    }
}
echo implode(",", Cache::get("ab")), implode(",", Cache::get("ab")), "|";
$f = function (): array { static $c = null; if (!$c) { $c = [7]; } return $c; };
echo count($f()), $f()[0], "|";
function wrong(int $n): array { static $c = null; $c = $n > 1 ? [$n] : "text"; return $c; }
function guarded(int $n): string {
    try { return "ok" . wrong($n)[0]; } catch (TypeError $e) { return $e->getMessage(); }
}
echo guarded($argc + 1), "|", guarded($argc);
"#,
        "1.5,2.5|1.5,2.5|0s1s1|11|[null,[1,2]]|ab,2ab,2|17|ok2|\
         wrong(): Return value must be of type array, string returned",
    );
}
