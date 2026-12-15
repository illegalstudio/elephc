//! Purpose:
//! Verifies that a first-class callable used only as a branch condition releases the Closure it
//! built and, for `$obj->m(...)`, the temporary receiver it captured.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Every fixture runs under heap debug, so a stranded closure or receiver shows up as a leak
//!   summary; the output assertions pin that nothing was released twice.
//! - Shapes cover the ternary and `if` conditions, discarded statements, call arguments, the
//!   unset-after-assign form, function bodies and the static `C::s(...)` form.

use crate::support::*;

/// Asserts a successful run with the given stdout and a clean heap-debug leak summary.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A temporary receiver's closure used as a ternary condition releases the object and closure.
#[test]
fn test_core_method_callable_of_temporary_as_ternary_condition_is_released() {
    assert_clean(
        r#"<?php
class C { public function m(int $x = 0) { return 1; } }
$x = (new C())->m(...) ? "p" : "q";
echo $x, "\n";
"#,
        "p\n",
    );
}

/// The same closure as an `if` condition and as a discarded statement is released.
#[test]
fn test_core_method_callable_of_temporary_as_if_condition_or_statement_is_released() {
    assert_clean(
        r#"<?php
class C { public function m(int $x = 0) { return 1; } }
if ((new C())->m(...)) { echo "y\n"; }
if (!(new C())->m(...)) { echo "no\n"; } else { echo "else\n"; }
(new C())->m(...);
$f = (new C())->m(...); unset($f);
var_dump(is_callable((new C())->m(...)));
"#,
        "y\nelse\nbool(true)\n",
    );
}

/// Inside a function body, repeated in a loop, the per-iteration closure does not accumulate.
#[test]
fn test_core_method_callable_of_temporary_in_function_loop_is_released() {
    assert_clean(
        r#"<?php
class C { public function m(int $x = 0) { return 1; } }
function g(int $n): int {
    $hits = 0;
    for ($i = 0; $i < $n; $i++) {
        $hits += (new C())->m(...) ? 1 : 0;
        if ((new C())->m(...)) { $hits++; }
    }
    return $hits;
}
echo g(40), "\n";
"#,
        "80\n",
    );
}

/// A static method callable used as a condition releases its closure; a kept one still calls.
#[test]
fn test_core_static_method_callable_as_condition_is_released() {
    assert_clean(
        r#"<?php
class C { public static function s() { return 2; } public function m() { return 1; } }
$x = C::s(...) ? "p" : "q";
echo $x, "\n";
if (C::s(...)) { echo "y\n"; }
$h = C::s(...);
echo $h(), "\n";
$k = (new C())->m(...);
echo $k(), "\n";
"#,
        "p\ny\n2\n1\n",
    );
}
