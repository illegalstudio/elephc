//! Purpose:
//! Regression tests for generated-symbol and assembly-label collisions between unrelated PHP
//! declarations whose names differ only in where an underscore or a non-ASCII character falls.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture used to either miscompile (two declarations sharing one storage cell) or fail
//!   to assemble with a duplicate-symbol error, so "compiles and matches PHP" is the assertion.
//! - Expected outputs are PHP 8.4 reference outputs; the fixtures avoid runtime-unknown values so
//!   they stay readable, and none of them are constant-foldable across calls.

use crate::support::*;

/// Verifies two classes whose static properties share a mangled `<class>_<property>` spelling
/// keep separate storage. `a::$u_b` and `a_u::$b` both mangled to `_static_prop_a_u_u_b`, so the
/// duplicate `.comm` directives merged and both reads observed the last writer.
#[test]
fn test_static_properties_of_underscore_ambiguous_classes_do_not_share_storage() {
    let out = compile_and_run(
        r#"<?php
class a   { static $u_b = 1; }
class a_u { static $b   = 2; }
echo a::$u_b, ",", a_u::$b;
"#,
    );
    assert_eq!(out, "1,2");
}

/// Verifies methods on two classes whose mangled `<class>_<method>` spellings coincide still
/// assemble. `a::u_b()` and `a_u::b()` both produced `_method_a_u_u_b`, so valid PHP failed to
/// compile with an `already defined` assembler error.
#[test]
fn test_methods_of_underscore_ambiguous_classes_compile_and_dispatch() {
    let out = compile_and_run(
        r#"<?php
class a   { function u_b() { echo "A"; } }
class a_u { function b()   { echo "B"; } }
$x = new a();   $x->u_b();
$y = new a_u(); $y->b();
"#,
    );
    assert_eq!(out, "AB");
}

/// Verifies static methods and enum cases survive the same ambiguous class/member join that broke
/// instance methods.
#[test]
fn test_static_methods_and_enum_cases_of_underscore_ambiguous_names_compile() {
    let out = compile_and_run(
        r#"<?php
class s   { static function u_m() { echo "S"; } }
class s_u { static function m()   { echo "T"; } }
enum e   { case u_c; }
enum e_u { case c; }
s::u_m();
s_u::m();
echo e::u_c->name, e_u::c->name;
"#,
    );
    assert_eq!(out, "STu_cc");
}

/// Verifies a static local named `$x_init` no longer aliases the one-shot initialization flag of
/// static `$x`. The flag used to be `<storage symbol>_init` built from the raw PHP variable name,
/// so writing `$x_init = 0` cleared `$x`'s flag and re-ran its initializer on the next call.
#[test]
fn test_static_local_named_init_does_not_alias_another_statics_flag() {
    let out = compile_and_run(
        r#"<?php
function f($n) {
    static $x = 5;
    static $x_init = 7;
    $x_init = 0;
    $x = $x + $n;
    return $x;
}
echo f(1), ";", f(1);
"#,
    );
    assert_eq!(out, "6;7");
}

/// Verifies static locals of two distinct functions keep separate cells when the function names
/// differ only by an underscore versus a non-ASCII character. The old fragment helper mapped every
/// non-ASCII byte to `_`, so `fragment("aéb") + "_c"` collided with `fragment("a") + "_b_c"`.
#[test]
fn test_static_locals_do_not_collide_across_underscore_ambiguous_functions() {
    let out = compile_and_run(
        r#"<?php
function a($n)   { static $b_c = 1; $b_c = $b_c + $n; return $b_c; }
function aéb($n) { static $c   = 2; $c   = $c   + $n; return $c; }
echo a(0), ",", aéb(0), ",", a(20), ",", aéb(40);
"#,
    );
    assert_eq!(out, "1,2,21,42");
}

/// Verifies a class's static method and a same-named function's static local no longer share the
/// `_static_` prefix. `A::m()` and `function A() { static $m; }` both produced `_static_A_m`,
/// which the assembler rejected as an `invalid symbol redefinition` of a code label by a `.comm`.
#[test]
fn test_static_method_and_static_local_of_same_named_function_do_not_collide() {
    let out = compile_and_run(
        r#"<?php
class A { static function m() { return 7; } }
function A($n) { static $m = 5; $m = $m + $n; return $m; }
echo A::m(), ",", A(1);
"#,
    );
    assert_eq!(out, "7,6");
}

/// Verifies two functions whose names differ only by an underscore versus a non-ASCII character
/// emit distinct internal labels. Both used to produce `_eir_a_b_if_else_3`, so the assembler
/// rejected the program with a duplicate-label error.
#[test]
fn test_internal_labels_do_not_collide_across_underscore_ambiguous_functions() {
    let out = compile_and_run(
        r#"<?php
function a_b($n) { if ($n > 0) { echo "p"; } else { echo "n"; } }
function aéb($n) { if ($n > 0) { echo "P"; } else { echo "N"; } }
a_b(1); aéb(1); a_b(-1); aéb(-1);
"#,
    );
    assert_eq!(out, "pPnN");
}


/// `class_alias()` with a literal `false` third argument is still statically resolvable.
///
/// That argument is PHP's `$autoload` -- whether to autoload the ORIGINAL class before aliasing.
/// It says nothing about whether the two names are known at compile time, but refusing it made
/// the whole call "requires statically resolvable class names", which is what kept Symfony's
/// generated container out of the compiled world: it emits
/// `\class_alias(\ContainerXXXX\App_KernelProdContainer::class, App_KernelProdContainer::class, false)`,
/// both names `::class` constants.
///
/// Oracle: `php -n` prints the asserted line.
#[test]
fn test_class_alias_accepts_a_literal_false_autoload_flag() {
    let out = compile_and_run(
        r#"<?php
namespace Inner {
    class Original { public function hello(): string { return 'hi'; } }
}
namespace {
    if (!\class_exists(\Aliased::class, false)) {
        \class_alias(\Inner\Original::class, \Aliased::class, false);
    }
    $a = new \Aliased();
    echo $a->hello(), '|', var_export($a instanceof \Inner\Original, true),
         '|', var_export(\class_exists(\Aliased::class, false), true);
}
"#,
    );
    assert_eq!(out, "hi|true|true");
}

/// Verifies a user `function main()` runs beside the script's top-level code (#2537). The script
/// body was lowered under the same name, so the entry-point lookup took the user function for the
/// program entry: only its body ran and every top-level statement was dropped.
#[test]
fn test_user_function_named_main_keeps_the_top_level_code() {
    let out = compile_and_run(
        r#"<?php
function main() { echo "in main\n"; }
echo "before\n";
main();
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nin main\nafter\n");
}

/// Verifies a user `main()` receives its arguments and returns to its caller, including when an
/// earlier function calls it. The entry point used to run its body with no argument passed.
#[test]
fn test_user_function_named_main_takes_arguments_and_returns() {
    let out = compile_and_run(
        r#"<?php
function helper() { return main(5) + 1; }
function main(int $n) { echo "n=$n\n"; return $n * 2; }
echo "before\n";
echo main(21), "\n";
echo helper(), "\n";
echo function_exists("main") ? "yes" : "no", "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nn=21\n42\nn=5\n11\nyes\nafter\n");
}

/// Verifies a user `main()` called by name through `call_user_func()` and a string callable.
#[test]
fn test_user_function_named_main_is_callable_by_name() {
    let out = compile_and_run(
        r#"<?php
function main($x = "none") { echo "main($x)\n"; return 7; }
echo "before\n";
echo call_user_func("main"), "\n";
echo call_user_func("main", "a"), "\n";
$f = "main";
echo $f("b"), "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nmain(none)\n7\nmain(a)\n7\nmain(b)\n7\nafter\n");
}

/// Verifies a conditionally declared user `main()` and the top-level code around it both run.
#[test]
fn test_conditionally_declared_user_function_named_main() {
    let out = compile_and_run(
        r#"<?php
echo "before\n";
if (true) {
    function main($x) { return "cond $x"; }
}
echo main("ok"), "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\ncond ok\nafter\n");
}

/// Verifies a user `main()` and the script body keep separate `static` locals. Both bodies used
/// to carry the name `main`, so they mapped to the same static-local storage symbols.
#[test]
fn test_user_function_named_main_has_its_own_static_locals() {
    let out = compile_and_run(
        r#"<?php
function main() { static $n = 0; $n++; return $n; }
static $n = 100;
$n++;
echo main(), main(), " ", $n, "\n";
"#,
    );
    assert_eq!(out, "12 101\n");
}

/// Verifies a user `main()` declared in a required file is emitted and callable directly, through
/// `call_user_func()` and through a string callable. The build used to fail to link with `_fn_main`
/// undefined.
#[test]
fn test_user_function_named_main_declared_in_an_included_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
echo "before\n";
require __DIR__ . "/inc.php";
echo main(4), "\n";
echo call_user_func("main", 5), "\n";
$f = "main";
echo $f(6), "\n";
echo function_exists("main") ? "yes" : "no", "\n";
echo "after\n";
"#,
            ),
            (
                "inc.php",
                r#"<?php
function main(int $n): string { return "inc " . str_repeat("x", $n); }
"#,
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "before\ninc xxxx\ninc xxxxx\ninc xxxxxx\nyes\nafter\n");
}

/// Verifies the script body is not visible as a PHP function, with or without a user `main()`.
/// Its EIR function used to be listed and callable under the name `main`.
#[test]
fn test_script_body_is_not_a_php_function() {
    let out = compile_and_run(
        r#"<?php
function foo() {}
echo implode(",", get_defined_functions()["user"]), "\n";
var_dump(function_exists("main"), function_exists("{main}"), is_callable("main"), is_callable("{main}"));
"#,
    );
    assert_eq!(out, "foo\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n");
    let out = compile_and_run(
        r#"<?php
function foo() {}
function main() { return 3; }
echo implode(",", get_defined_functions()["user"]), "\n";
var_dump(function_exists("main"), function_exists("{main}"), is_callable("main"), is_callable("{main}"));
"#,
    );
    assert_eq!(out, "foo,main\nbool(true)\nbool(false)\nbool(true)\nbool(false)\n");
}

/// Verifies `main(...)` builds a closure over the user `main()`, not over the script body
/// (#2573). Expected output is PHP 8.5's.
#[test]
fn test_user_function_named_main_as_first_class_callable() {
    let out = compile_and_run(
        r#"<?php
function main(int $n) { return "main $n"; }
echo "before\n";
$f = main(...);
echo $f(3), "\n";
echo get_class($f), "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nmain 3\nClosure\nafter\n");
}

/// Verifies `array_map('main', ...)` resolves the string callable to the user `main()` (#2573).
/// Expected output is PHP 8.5's.
#[test]
fn test_user_function_named_main_as_array_map_callback() {
    let out = compile_and_run(
        r#"<?php
function main($n) { return $n * 10; }
echo "before\n";
echo implode(",", array_map('main', [1, 2, 3])), "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\n10,20,30\nafter\n");
}

/// Verifies `new ReflectionFunction('main')` reflects and invokes the user `main()` (#2573).
/// Expected output is PHP 8.5's.
#[test]
fn test_user_function_named_main_through_reflection_function() {
    let out = compile_and_run(
        r#"<?php
function main(int $n = 4) { return $n + 1; }
echo "before\n";
$r = new ReflectionFunction('main');
echo $r->getName(), " ", $r->getNumberOfParameters(), " ", $r->isUserDefined() ? "user" : "internal", "\n";
echo $r->invoke(2), " ", $r->invoke(), "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nmain 1 user\n3 5\nafter\n");
}

/// Verifies function names stay case-insensitive for a user `main()`: `MAIN()`, `Main()` and
/// `call_user_func('MAIN')` all reach it (#2573). Expected output is PHP 8.5's.
#[test]
fn test_user_function_named_main_called_in_another_case() {
    let out = compile_and_run(
        r#"<?php
function main($x) { return "main $x"; }
echo "before\n";
echo MAIN(1), "\n";
echo Main(2), "\n";
echo call_user_func('MAIN', 3), "\n";
var_dump(function_exists('MAIN'));
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nmain 1\nmain 2\nmain 3\nbool(true)\nafter\n");
}

/// Verifies an unqualified `main()` inside a namespace falls back to the global user `main()`,
/// as does `\main()` (#2573). Expected output is PHP 8.5's.
#[test]
fn test_user_function_named_main_reached_from_a_namespace() {
    let out = compile_and_run(
        r#"<?php
namespace {
    function main($n) { return "global main $n"; }
}
namespace App {
    echo "before\n";
    echo main(5), "\n";
    echo \main(6), "\n";
    echo "after\n";
}
"#,
    );
    assert_eq!(out, "before\nglobal main 5\nglobal main 6\nafter\n");
}

/// Verifies `eval()` code calling `main()` reaches the compiled user `main()` (#2573). Expected
/// output is PHP 8.5's.
#[test]
fn test_user_function_named_main_called_from_eval() {
    let out = compile_and_run(
        r#"<?php
function main($n) { return $n * 21; }
echo "before\n";
echo eval('return main(2);'), "\n";
echo "after\n";
"#,
    );
    assert_eq!(out, "before\n42\nafter\n");
}

/// A function declared unconditionally and again behind `if (!function_exists(...))` is ONE php
/// function: the guard is false, so the guarded body never runs and the declaration keeps its
/// first body. Emitting both spelled one entry symbol twice and the assembler rejected the
/// listing (`symbol '_fn_…' is already defined`) — the shape every polyfill uses when the native
/// extension it backfills is also compiled in.
#[test]
fn test_guarded_redeclaration_of_a_declared_function_keeps_one_body() {
    let out = compile_and_run(
        r#"<?php
function guarded_redeclare(): int { return 1; }
if (!function_exists('guarded_redeclare')) {
    function guarded_redeclare(): int { return 2; }
}
echo guarded_redeclare(), "\n";
"#,
    );
    // `php -n` 8.5.10 prints exactly this.
    assert_eq!(out, "1\n");
}
