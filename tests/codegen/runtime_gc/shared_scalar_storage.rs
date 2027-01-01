//! Purpose:
//! Heap-debug regressions for scalar storages that outlive the flow facts of one name: an inline
//! `static` and the cell two locals share through `=&`.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - Every expected output is PHP's. A store may change the type of the value, and the next call
//!   or the other name must read exactly what was stored.
//! - Each fixture runs with and without the EIR optimizer and must leave the heap clean.
//! - Stores the design forbids must be refused by the checker, never by the backend.

use crate::support::{
    compile_and_run_with_heap_debug, compile_cli_file_with_flags_expect_failure, without_ir_opt,
};

/// Runs `body` as a program with the EIR optimizer on and off, and checks its output and heap.
fn assert_output(body: &str, expected: &str) {
    let source = format!("<?php\n{body}");
    let optimized = compile_and_run_with_heap_debug(&source);
    let unoptimized = without_ir_opt(|| compile_and_run_with_heap_debug(&source));
    for out in [optimized, unoptimized] {
        assert!(out.success, "program failed: {}{}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "shared scalar leaked: {}",
            out.stderr
        );
    }
}

/// Checks that compiling `body` fails with a diagnostic that contains `message`.
fn assert_refused(body: &str, message: &str) {
    let out = compile_cli_file_with_flags_expect_failure(&format!("<?php\n{body}"), &[]);
    assert!(out.contains(message), "unexpected diagnostic: {out}");
    assert!(!out.contains("EIR backend error"), "refused by the backend: {out}");
}

/// A static integer that overflows is the float PHP computes on the next call.
#[test]
fn test_inline_static_overflow_promotes_to_float() {
    assert_output(
        r#"function f() { static $n = PHP_INT_MAX; echo $n; $n++; }
f(); f(); echo "\n";
function down() { static $n = PHP_INT_MIN; $old = $n; --$n; return $old; }
var_dump(down(), down());
function add() { static $n = PHP_INT_MAX; $old = $n; $n = $n + 1; return $old; }
var_dump(add(), add());
function mul() { static $n = PHP_INT_MAX; $old = $n; $n *= 2; return $old; }
var_dump(mul(), mul());
class C { function up() { static $n = PHP_INT_MAX; return $n++; } }
$c = new C; var_dump($c->up(), $c->up());
"#,
        "92233720368547758079.2233720368548E+18\n\
         int(-9223372036854775808)\nfloat(-9.223372036854776E+18)\n\
         int(9223372036854775807)\nfloat(9.223372036854776E+18)\n\
         int(9223372036854775807)\nfloat(1.8446744073709552E+19)\n\
         int(9223372036854775807)\nfloat(9.223372036854776E+18)\n",
    );
}

/// A static keeps a null or a float a call stored in it, and typed results see the change.
#[test]
fn test_inline_static_keeps_a_store_of_another_type() {
    assert_output(
        r#"function f() { static $n = 0; $old = $n; $n = $n === 0 ? null : 2.5; return $old; }
var_dump(f(), f(), f());
function g() { static $n = 1; var_dump($n); $n = null; }
g(); g();
function h() { static $n = 0; echo ($n = 1.5), "|"; var_dump($n); $n = null; }
h(); h();
"#,
        "int(0)\nNULL\nfloat(2.5)\nint(1)\nNULL\n1.5|float(1.5)\n1.5|float(1.5)\n",
    );
}

/// An int counter works wherever an int does, and a static array can store it.
#[test]
fn test_inline_static_counter_is_usable_as_an_int() {
    assert_output(
        r#"function id() { static $n = 0; return ++$n; }
function twice(int $v): int { return $v * 2; }
function log_id() { static $n = 0; static $m = ["a" => 1]; $m["k$n"] = $n; $n++; return count($m); }
function first() { static $n = 0; static $a = [10, 20]; $r = $a[0]; $n += 3; $a[0] = $n; $x = $n; $a[] = $x; return $r + count($a); }
function push(array &$out) { static $n = 0; $out[] = $n++; }
function add(array $a) { $a[] = id(); return $a; }
echo twice(id()), str_repeat("x", id()), [5, 6, 7, 8][id()], id() === 4 ? "y" : "n", "\n";
echo log_id(), log_id(), " ", first(), " ", first(), "\n";
$o = [9]; push($o); push($o); echo implode(",", $o), " ", implode(",", add([1, 2])), "\n";
"#,
        "2xx8y\n23 13 7\n9,0,1 1,2,5\n",
    );
}

/// Dropping the class whose method takes a reference must not change how the static is stored.
#[test]
fn test_static_passed_to_a_method_of_a_pruned_class() {
    assert_output(
        r#"class C { function put(&$v) { $v++; } }
class D { function put($v) { echo $v; } }
function f($o) { static $n = 0; $o->put($n); $n = 'x'; }
f(new D); f(new D); echo "\n";
class S { static function keep(&$v) { $v = 1; } }
class T { static function keep($v) { var_dump($v); } }
function g() { static $n = 0; T::keep($n); $n = 1.5; }
g(); g();
"#,
        "0x\nint(0)\nfloat(1.5)\n",
    );
}

/// Every name of an aliased int reads the null, float or overflowed value stored through one.
#[test]
fn test_aliased_int_takes_other_types() {
    assert_output(
        r#"function none() { $n = 0; $x = &$n; $x = null; var_dump($n, $x); return $n; }
var_dump(none());
function real() { $n = 0; $x = &$n; $x = 1.5; var_dump($n, $x); return $n; }
var_dump(real());
function over() { $n = PHP_INT_MAX; $x = &$n; $x = $x + 1; var_dump($n); }
over();
function inc() { $n = PHP_INT_MAX; $x = &$n; $x++; var_dump($n); }
inc();
function source() { $n = 0; $x = &$n; $n = 2.5; var_dump($x); }
source();
function chain() { $n = 1; $a = &$n; $b = &$a; $b = null; var_dump($n, $a); $n = 3; var_dump($b); }
chain();
$n = 0; $x = &$n; $x = null; var_dump($n); $x = 1.5; var_dump($n);
"#,
        "NULL\nNULL\nNULL\nfloat(1.5)\nfloat(1.5)\nfloat(1.5)\n\
         float(9.223372036854776E+18)\nfloat(9.223372036854776E+18)\nfloat(2.5)\n\
         NULL\nNULL\nint(3)\nNULL\nfloat(1.5)\n",
    );
}

/// A `foreach` over floats binds each element into the cell of an int alias.
#[test]
fn test_foreach_binds_floats_into_an_aliased_int() {
    assert_output(
        r#"function f() { $n = 0; $x = &$n; foreach ([1.5, 2.5] as $x) { var_dump($n); } var_dump($n, $x); }
f();
function keys() { $n = 0; $k = &$n; foreach (["a" => 1] as $k => $v) { var_dump($n); } }
keys();
"#,
        "float(1.5)\nfloat(2.5)\nfloat(2.5)\nfloat(2.5)\nstring(1) \"a\"\n",
    );
}

/// An alias bound in a loop changes what the code above it reads and returns next time.
#[test]
fn test_alias_bound_in_a_loop_is_read_above_the_binding() {
    assert_output(
        r#"function copy_above() { $n = 0; for ($i = 0; $i < 2; $i++) { $y = $n; $x = &$n; $x = null; } return $y; }
var_dump(copy_above());
function return_above(int $n) { for ($i = 0; $i < 2; $i++) { if ($i == 1) return $n; $x = &$n; $x = 2.5; } return 7; }
var_dump(return_above(1));
function text(string $n) { for ($i = 0; $i < 2; $i++) { if ($i == 1) return $n; $x = &$n; $x = "abc" . $i; } return "q"; }
var_dump(text("z"));
function target() { $n = 0; $x = 1; for ($i = 0; $i < 2; $i++) { $y = $x; $x = &$n; $x = 2.5; } return $y; }
var_dump(target());
function nullable(?int $v) { $v ??= 1; $x = &$v; $x = null; var_dump($v); $x = 3; return $v; }
var_dump(nullable(null));
"#,
        "NULL\nfloat(2.5)\nstring(4) \"abc0\"\nfloat(2.5)\nNULL\nint(3)\n",
    );
}

/// `++` through a name that is bound to a local and to a typed property keeps both integers.
#[test]
fn test_increment_through_a_name_bound_to_typed_storage() {
    assert_output(
        r#"class P { public int $c = 1; }
function f() { $p = new P; $n = 5; $r = &$n; $r++; $r = &$p->c; $r++; var_dump($n, $p->c); }
f();
"#,
        "int(6)\nint(2)\n",
    );
}

/// Where a cell has to stay an integer, an overflowing `++` is a catchable `TypeError` in both
/// optimizer modes and leaves the value alone; it never wraps.
#[test]
fn test_increment_overflow_of_an_integer_cell_throws() {
    assert_output(
        r#"class P { public int $c = 1; }
function f() {
    $p = new P; $n = PHP_INT_MAX; $r = &$p->c; $r = &$n;
    try { ++$r; } catch (TypeError $e) { echo $e->getMessage(), "|", $n, "\n"; }
}
f();
function declared() {
    int $n = PHP_INT_MAX; $x = &$n;
    try { $x++; } catch (TypeError $e) { echo get_class($e), "|", $n, "\n"; }
    $n = 4; $x++; echo $n, "\n";
}
declared();
"#,
        "$r is bound by reference to an integer and cannot become a float|9223372036854775807\n\
         TypeError|9223372036854775807\n5\n",
    );
}

/// Types the checker keeps apart, and locals declared with a type, are refused with a reason.
#[test]
fn test_stores_the_design_forbids_are_refused_by_the_checker() {
    assert_refused(
        "function f() { static $n = 0; $n = 'x'; } f();",
        "cannot reassign $n from int to string",
    );
    assert_refused(
        "function f() { $n = 0; $x = &$n; $x = 'x'; } f();",
        "cannot reassign $x from int to string",
    );
    assert_refused(
        "function f() { int $n = 0; $x = &$n; $x = null; } f();",
        "it is bound by reference to $n, which is declared with a type",
    );
    assert_refused(
        "class P { public int $c = 1; } \
         function f() { $p = new P; $n = 1; $r = &$p->c; $r = &$n; $r = null; echo $n; } f();",
        "$r cannot be bound by reference to this `int` storage",
    );
}
