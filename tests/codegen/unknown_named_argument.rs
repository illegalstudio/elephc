//! Purpose:
//! Pins php's run-time handling of a named argument no parameter declares: the program builds and
//! the call throws a catchable `Error: Unknown named parameter $x`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop unknown_named_argument` through the Rust harness.
//!
//! Key details:
//! - Every expectation is what `php -n` printed. Arguments before the unknown one (and the
//!   unknown one's value) are evaluated; later ones are not.

use crate::support::*;

/// Function, method, static method, closure and builtin calls all defer to run time.
#[test]
fn test_unknown_named_argument_throws_error_at_run_time_for_every_call_form() {
    let out = compile_and_run(
        r#"<?php
function f($a, $b = 2) { return $a + $b; }
class K { function m($a) { return $a; } static function s($a) { return $a; } }
function side($x) { echo "side$x\n"; return $x; }
try { f(side(1), c: side(3), d: side(4)); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { (new K)->m(1, zz: 2); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { K::s(1, yy: 2); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$c = function ($a) { return $a; };
try { $c(1, q: 2); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { strlen(string: "a", nope: 1); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { printf(format: "%s", values: "x"); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
function g($a) { return func_num_args(); }
try { g(1, c: 3); } catch (Error $e) { echo $e->getMessage(), "\n"; }
echo f(1, b: 5), "\n";
"#,
    );
    assert_eq!(
        out,
        "side1\nside3\nError: Unknown named parameter $c\nUnknown named parameter $zz\nUnknown named parameter $yy\nUnknown named parameter $q\nUnknown named parameter $nope\nArgumentCountError: printf() does not accept unknown named parameters\nUnknown named parameter $c\n6\n"
    );
}

/// A function that only carries the hidden argument collector still rejects an unknown named
/// argument (php accepts extra positional ones). `php -n`: `Error: Unknown named parameter $c`.
#[test]
fn test_surplus_named_argument_to_introspecting_function_throws() {
    let out = compile_and_run(
        r#"<?php
function f($a) { return func_num_args(); }
try { echo f(1, c: 3); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Error: Unknown named parameter $c\n");
}

/// The explicit Closure factory rejects names outside its signature.
/// `php -n`: `Error: Unknown named parameter $nope`.
#[test]
fn test_dynamic_first_class_callable_factory_unknown_named_argument_throws() {
    let out = compile_and_run(
        r#"<?php
$name = 'strtoupper';
try { Closure::fromCallable(nope: $name); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Error: Unknown named parameter $nope\n");
}

/// A user function given a name it does not declare. `php -n`: `Error: Unknown named parameter $age`.
#[test]
fn test_named_arguments_unknown_parameter_throws() {
    let out = compile_and_run(
        r#"<?php
function greet($name) { echo $name; }
try { greet(age: 30); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Error: Unknown named parameter $age\n");
}

/// A builtin given a name it does not declare. `php -n`: `Error: Unknown named parameter $value`.
#[test]
fn test_named_arguments_unknown_builtin_parameter_throws() {
    let out = compile_and_run(
        r#"<?php
try { strlen(value: "hello"); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Error: Unknown named parameter $value\n");
}

/// A variadic builtin cannot be addressed by an undeclared name.
/// `php -n`: `ArgumentCountError: printf() does not accept unknown named parameters`.
#[test]
fn test_named_arguments_builtin_variadic_named_parameter_throws() {
    let out = compile_and_run(
        r#"<?php
try { printf(format: "%s", values: "hello"); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "ArgumentCountError: printf() does not accept unknown named parameters\n");
}

/// An extern (FFI) function given a name it does not declare. php has no `extern`; the call
/// throws the same `Error: Unknown named parameter $value` a user function does.
#[test]
fn test_named_arguments_unknown_extern_parameter_throws() {
    let out = compile_and_run(
        r#"<?php
extern function abs(int $n): int;
try { abs(value: -1); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Error: Unknown named parameter $value\n");
}
