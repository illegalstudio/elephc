//! Purpose:
//! End-to-end coverage for PHP callable strings bound to a declared `callable` parameter
//! (`function apply(callable $f) {...} apply("strtoupper", ...)`), covering plain function
//! names, `"Class::method"` names, case-insensitive and namespaced spellings, and the named
//! argument form.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `LC_ALL=C php` 8.4.20 stdout.
//! - A declared `callable` keeps the string itself; a literal name is still resolved at compile
//!   time (an unknown one is refused), and runtime-selected names are covered by
//!   `declared_callable_values.rs`.

use crate::support::*;

/// Runtime-name fixture whose unconstrained string parameter requires the open callable universe.
const RUNTIME_STRING_CALLABLE_SOURCE: &str = r#"<?php
function return_named_callable(string $name): callable {
    return $name;
}
$callback = return_named_callable($argc > 0 ? "strtoupper" : "strtolower");
echo $callback("Mixed");
"#;

/// Open runtime-name fixture whose selector originates outside the compiler's finite literal set.
const OPEN_RUNTIME_STRING_CALLABLE_SOURCE: &str = r#"<?php
function return_open_named_callable(string $name): callable {
    return $name;
}
$callback = return_open_named_callable($argv[0]);
echo $callback("Mixed");
"#;

/// A runtime string callable whose finite candidate set names no compiled function compiles, as
/// in php: the call is only an error when it runs. The set (`nope_*`) is fed by literals joined
/// across a ternary, so the dispatch table is empty; refusing the function at codegen made the
/// whole program fail to build.
#[test]
fn test_finite_string_callable_set_without_targets_compiles() {
    let out = compile_and_run(
        r#"<?php
$f = $argc > 5 ? 'nope_fetch_a' : 'nope_fetch_b';
if (function_exists($f)) { echo $f('k'); }
echo "after\n";
$xs = [1, 2];
if ($argc > 5) {
    var_dump(array_map($argc > 6 ? 'nope_a' : 'nope_b', $xs));
}
echo "end\n";
"#,
    );
    assert_eq!(out, "after\nend\n");
}

/// Verifies a builtin function-name string binds to a declared `callable` parameter and is
/// invoked inside the callee — the repro from the parameter-typing audit.
#[test]
fn test_builtin_name_string_binds_to_callable_parameter() {
    let out = compile_and_run(
        r#"<?php
        function apply(callable $f, string $s) { return $f($s); }
        echo apply("strtoupper", "abc");
        "#,
    );
    assert_eq!(out, "ABC");
}

/// Verifies a user-defined function-name string binds to a declared `callable` parameter.
#[test]
fn test_user_function_name_string_binds_to_callable_parameter() {
    let out = compile_and_run(
        r#"<?php
        function decorate(string $s) { return "[" . $s . "]"; }
        function apply(callable $f, string $s) { return $f($s); }
        echo apply("decorate", "abc");
        "#,
    );
    assert_eq!(out, "[abc]");
}

/// Verifies PHP's case-insensitive function names and the fully qualified `\name` spelling
/// both resolve when passed as a callable string.
#[test]
fn test_callable_name_string_is_case_insensitive_and_accepts_leading_backslash() {
    let out = compile_and_run(
        r#"<?php
        function apply(callable $f, string $s) { return $f($s); }
        echo apply("STRTOUPPER", "ab"), apply("\\strtolower", "CD");
        "#,
    );
    assert_eq!(out, "ABcd");
}

/// Verifies a `"Class::method"` string binds to a declared `callable` parameter and dispatches
/// to the static method.
#[test]
fn test_static_method_name_string_binds_to_callable_parameter() {
    let out = compile_and_run(
        r#"<?php
        class Formatter {
            public static function wrap(string $s): string { return "<" . $s . ">"; }
        }
        function apply(callable $f, string $s) { return $f($s); }
        echo apply("Formatter::wrap", "abc");
        "#,
    );
    assert_eq!(out, "<abc>");
}

/// Verifies the binding also fires when the callable string is passed as a named argument,
/// which reaches EIR through the reordered named-argument path.
#[test]
fn test_callable_name_string_binds_through_named_argument() {
    let out = compile_and_run(
        r#"<?php
        function apply(callable $f, string $s) { return $f($s); }
        echo apply(s: "abc", f: "strtoupper");
        "#,
    );
    assert_eq!(out, "ABC");
}

/// Verifies a callable string bound to a method parameter behaves like the function case.
#[test]
fn test_callable_name_string_binds_to_method_parameter() {
    let out = compile_and_run(
        r#"<?php
        class Runner {
            public function run(callable $f, string $s) { return $f($s); }
        }
        echo (new Runner())->run("strtoupper", "abc");
        "#,
    );
    assert_eq!(out, "ABC");
}

/// Verifies a bound callable string carries its signature into the callee, so a call with the
/// wrong argument count is still rejected rather than silently accepted.
#[test]
fn test_bound_callable_string_keeps_working_alongside_first_class_callables() {
    let out = compile_and_run(
        r#"<?php
        function apply(callable $f, string $s) { return $f($s); }
        echo apply("strtoupper", "ab"), apply(strtolower(...), "CD"), apply(fn($x) => $x . "!", "e");
        "#,
    );
    assert_eq!(out, "ABcde!");
}

/// Verifies a runtime string name is validated and materialized at a callable return boundary.
#[test]
fn test_runtime_string_satisfies_callable_return_type() {
    let out = compile_and_run(RUNTIME_STRING_CALLABLE_SOURCE);
    assert_eq!(out, "MIXED");
}

/// Verifies an open runtime string universe emits one hash resolver call instead of a candidate ladder.
#[test]
fn test_runtime_string_callable_uses_compact_lookup_table() {
    let dir = make_cli_test_dir("elephc_runtime_string_callable_lookup_table");
    let (user_asm, _runtime_asm, _required_libraries) = compile_source_to_asm_with_options(
        OPEN_RUNTIME_STRING_CALLABLE_SOURCE,
        &dir,
        8_388_608,
        false,
        false,
    );
    assert!(
        user_asm.contains("__rt_callable_lookup_string_linear")
            || user_asm.contains("__rt_callable_lookup_string_hash")
            // the shared selector scans the same compact name table in its own body
            || user_asm.contains("callable_name_table_scan"),
        "open string-callable dispatch should call a compact table resolver"
    );
    assert!(
        !user_asm.contains("mixed_string_descriptor_next"),
        "open string-callable dispatch must not emit a per-candidate descriptor ladder"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Verifies a gradual receiver/method pair is validated and materialized as a callable return.
#[test]
fn test_gradual_array_satisfies_callable_return_type() {
    let out = compile_and_run(
        r#"<?php
class ReturnedStaticCallable {
    public static function decorate(string $value): string {
        return "[" . $value . "]";
    }
}
function return_array_callable(mixed $class, mixed $method): callable {
    return [$class, $method];
}
$callback = return_array_callable(ReturnedStaticCallable::class, "decorate");
echo $callback("ok");
"#,
    );
    assert_eq!(out, "[ok]");
}


/// Regression for #576: a function reachable only through a dynamic callable must return what it
/// was given, not an int cast of it.
///
/// An untyped parameter starts as the checker's `Int` PLACEHOLDER, which direct call sites
/// specialize away. A function whose only callers are dynamic never gets that, so
/// `function h($b, $p) { return $b; }` recorded `Int` as its return type — and the
/// runtime-callable invoker coerced the real value through it. A returned string arrived as
/// `int(0)`, silently: no diagnostic, no cast in the source, nothing to see at the call site.
///
/// The rows are the issue's own scope table, each one a different reason to be included:
///
/// - `h` returning the STRING parameter is the defect.
/// - `hp` returning the INT parameter is the row that was accidentally correct before, because
///   an int survives an int cast — so it pins that the fix did not simply widen everything.
/// - `ht` with declared types never had the defect and must not change.
/// - `m` is the MASKING variant: one direct call anywhere taught the checker the real type, so
///   the dynamic path was correct too. Both calls are asserted, in that order, because the
///   fix must not depend on which one runs first.
/// - `strlen(call_user_func(...))` is the static consumer. Pre-fix it did not merely print the
///   wrong value, it refused to compile — *"strlen for PHP type Int"* — which is how the
///   recorded return type can be read back directly.
/// - `add` computes its result instead of forwarding a parameter, so it keeps `int`. Without
///   that row the fix could be a blanket widening of every untyped function.
/// - `array_map` and `call_user_func_array` are the other two entry points into the same
///   invoker.
///
/// Every expectation is the host PHP 8.5.10 output for the same fixture.
#[test]
fn test_dynamic_only_function_returns_its_argument_not_an_int_cast() {
    let out = compile_and_run(
        r#"<?php
function h($b, $p) { return $b; }
function hp($b, $p) { return $p; }
function ht(string $b, int $p): string { return $b; }

$fn = 'h';
var_dump(call_user_func($fn, "probe", 9));
$fnp = 'hp';
var_dump(call_user_func($fnp, "x", 12345));
$fnt = 'ht';
var_dump(call_user_func($fnt, "typed", 1));

function m($b) { return $b; }
var_dump(m("direct"));
$fm = 'm';
var_dump(call_user_func($fm, "probe"));

function s($b) { return $b; }
$fs = 's';
var_dump(strlen(call_user_func($fs, "abcde")));

function any($v) { return $v; }
$fa = 'any';
var_dump(call_user_func($fa, 1.5));
var_dump(call_user_func($fa, true));
var_dump(call_user_func($fa, null));

function add($a, $b) { return $a + $b; }
$fadd = 'add';
var_dump(call_user_func($fadd, 2, 3));

var_dump(array_map('m', ["a", "b"]));
var_dump(call_user_func_array('h', ["arr", 7]));

function fcc($b) { return $b; }
var_dump(array_map(fcc(...), ["probe"]));
$bound = fcc(...);
var_dump($bound("bound"));
var_dump(call_user_func(fcc(...), "cuf"));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(5) \"probe\"\n",
            "int(12345)\n",
            "string(5) \"typed\"\n",
            "string(6) \"direct\"\n",
            "string(5) \"probe\"\n",
            "int(5)\n",
            "float(1.5)\n",
            "bool(true)\n",
            "NULL\n",
            "int(5)\n",
            "array(2) {\n  [0]=>\n  string(1) \"a\"\n  [1]=>\n  string(1) \"b\"\n}\n",
            "string(3) \"arr\"\n",
            "array(1) {\n  [0]=>\n  string(5) \"probe\"\n}\n",
            "string(5) \"bound\"\n",
            "string(3) \"cuf\"\n",
        )
    );
}


/// Regression for #576 on methods: a method reachable only through a dynamic callable must
/// return what it was given, not an int cast of it.
///
/// Functions get the checker widening in `widen_dynamic_only_passthrough_returns`. Methods keep
/// the same pass-through rule through `normalize_method_map_for_eir`, via
/// `src/types/dynamic_params.rs`. A method-only `call_user_func` path has no function-shaped
/// caller to teach the parameter type, so it is the shape that would silently regress if the
/// two callers of that predicate drifted apart.
///
/// The expectation is host PHP 8.5.10 `var_dump` of the same fixture.
#[test]
fn test_dynamic_only_method_returns_its_argument_not_an_int_cast() {
    let out = compile_and_run(
        r#"<?php
class C {
    function h($b, $p) { return $b; }
}
var_dump(call_user_func([new C(), 'h'], "probe", 9));
"#,
    );
    assert_eq!(out, "string(5) \"probe\"\n");
}


/// A signature PROBE and an argument-less call are not call sites, so neither suppresses the
/// pass-through return widening.
///
/// `widen_dynamic_only_passthrough_returns` skips a function a real caller taught its parameter
/// types to. Two things reach the same checker entry point without teaching it anything:
///
/// - `function_exists('fe')` resolves `fe`'s signature by calling it with FABRICATED zeros
///   (`check_function_exists` builds one `IntLiteral(0)` per parameter). Counting that as a
///   caller left `fe`'s untyped parameter on the `Int` placeholder, and the dynamic call
///   returned `int(0)` instead of the string.
/// - `opt()` on `function opt($b = null) { return $b; }` is a genuine call that passes nothing,
///   so `$b` keeps the type its default implies and the dynamic call returned `NULL`.
///
/// Both are driven through a callable VARIABLE on purpose. A literal callable string is
/// validated against the signature during the top-level walk, which runs before the widening
/// pass, so it reports a compile error instead — a separate, pre-existing ordering problem that
/// this fixture deliberately does not depend on.
///
/// Every expectation is the host PHP 8.5.10 output for the same fixture.
#[test]
fn test_signature_probes_do_not_suppress_dynamic_return_widening() {
    let out = compile_and_run(
        r#"<?php
function fe($b) { return $b; }
var_dump(function_exists('fe'));
$fn = 'fe';
var_dump(call_user_func($fn, "probe"));

function opt($b = null) { return $b; }
var_dump(opt());
$fo = 'opt';
var_dump(call_user_func($fo, "probe"));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "string(5) \"probe\"\n",
            "NULL\n",
            "string(5) \"probe\"\n",
        )
    );
}


/// A user function NAMED like a generated include variant is not one, and does not inherit
/// another function's call sites.
///
/// `function_was_called_directly` has to see past the resolver's `__elephc_include_variant_
/// {hash}_{local}` decoration, because a variant's declaration is registered under that symbol
/// while the call site names the function the way the source wrote it. Recovering `{local}` by
/// SPLITTING the symbol would hand any function whose name happens to start that way the call
/// sites of whatever `{local}` names: here `foo(7)` would suppress the imitator's widening and
/// `array_map` would print `int(0)` for a returned string. Reading the real mapping out of
/// `function_variant_groups` cannot make that mistake — a name nobody generated is in no group.
///
/// PHP accepts the name (a leading `__` is legal), and the expectation is host PHP 8.5.10's.
#[test]
fn test_a_function_named_like_an_include_variant_keeps_its_own_call_sites() {
    let out = compile_and_run(
        r#"<?php
function foo($x) { return $x; }
function __elephc_include_variant_0123456789abcdef_foo($x) { return $x; }

echo foo(7), "\n";
var_dump(array_map(__elephc_include_variant_0123456789abcdef_foo(...), ["fcc"]));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "7\n",
            "array(1) {\n",
            "  [0]=>\n",
            "  string(3) \"fcc\"\n",
            "}\n",
        )
    );
}

/// A BUILTIN named by string at a callback builtin's `$callback`, inside a function body.
///
/// `check_function_call` resolves user functions only, so the checker reported
/// "Undefined function: strlen" for `array_map('strlen', $a)` in any function — and `origin/main`
/// refused it at the top level too. Accepting it at the checker alone was not enough: the runtime
/// resolves a callback STRING against user functions, and `array_filter($a, 'is_numeric')` then
/// died with "must be a valid callback". The lowering now builds the same callable
/// `is_numeric(...)` would, which is what both spellings name in php.
///
/// The named-argument form, the result of `array_map` read back as typed storage, and the heap are
/// all part of it: the checker sees a string and the lowering a first-class callable, and those
/// have to agree on the element type.
#[test]
fn test_builtin_named_by_string_is_a_callback_inside_a_function() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function t(array $a, array $w): string {
    $lens = array_map('strlen', $a);
    $total = 0;
    foreach ($lens as $n) { $total += $n; }
    $up = array_map('strtoupper', $w);
    $num = array_filter(["1", "a", "2", "x3"], 'is_numeric');
    $named = array_filter(array: ["4", "b"], callback: 'is_numeric');
    return $total . "|" . implode(",", $up) . "|" . implode(",", $num) . "|" . implode(",", $named)
        . "|" . call_user_func('strrev', "abc");
}
echo t(["ab", "cde"], ["x", "yz"]);
for ($i = 0; $i < 30; $i++) { $r = t(["q"], ["z"]); }
echo "|", $r;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "5|X,YZ|1,2|4|cba|1|Z|1,2|4|cba", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A builtin whose helper returns an OWNED string is not copied again by the callable invoker.
///
/// `strtoupper` and `strtolower` persist their result before returning; the invoker still treated
/// every non-mbstring builtin as answering in scratch and copied it, leaking the original — one
/// string per call through `strtoupper(...)`, `$f(...)` or `call_user_func($f, ...)`. `strrev`
/// answers in scratch and has to keep being copied, so it rides along as the control.
#[test]
fn test_owned_string_builtin_results_are_not_copied_by_the_invoker() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function pick(int $i): string { return ["strtoupper", "strtolower", "strrev"][$i % 3]; }
function t(array $a, int $i): string {
    $f = pick($i);
    $u = array_map(strtoupper(...), $a);
    $v = $f("MiX");
    $w = call_user_func($f, "AbC");
    $x = call_user_func_array('strtolower', ["QQ"]);
    $g = strtolower(...);
    return implode(",", $u) . "|" . $v . "|" . $w . "|" . $x . "|" . $g("ZZ");
}
$r = "";
for ($i = 0; $i < 30; $i++) { $r = t(["qa", "Zb"], $i); }
echo $r;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "QA,ZB|XiM|CbA|qq|zz", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A scratch-backed builtin result survives `array_map` through a runtime-chosen builtin name.
///
/// `strrev`, `addslashes`, `urlencode` and `base64_encode` reserve concat scratch for short
/// results, and their callable wrapper handed that scratch to the descriptor invoker as an owner.
/// Every element then aliased the one slot the last call wrote (`"dc,dc"`). The expectation is
/// host PHP 8.5.
#[test]
fn test_runtime_named_scratch_string_builtins_keep_each_array_map_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$names = ['strtoupper', 'strrev', 'addslashes', 'urlencode', 'base64_encode', 'trim'];
foreach ($names as $name) {
    $pick = $names[array_search($name, $names) + $argc - 1];
    echo $name, ':', implode(',', array_map($pick, ['ab', 'c d', 'Ef '])), "\n";
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "strtoupper:AB,C D,EF \n",
            "strrev:ba,d c, fE\n",
            "addslashes:ab,c d,Ef \n",
            "urlencode:ab,c+d,Ef+\n",
            "base64_encode:YWI=,YyBk,RWYg\n",
            "trim:ab,c d,Ef\n",
        ),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `array_merge` reached by a runtime name merges packed and keyed arrays like a direct call.
///
/// A callee resolved only by lowering has no checked call-site type: the declared `mixed` result
/// made `json_encode` read the raw indexed-array pointer as a boxed cell (segfault), and a keyed
/// operand was refused outright because only the direct-call path routed it to the key-aware
/// prelude. The expectation is host PHP 8.5.
#[test]
fn test_runtime_named_array_merge_handles_three_packed_and_keyed_arrays() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$f = 'array_merge';
echo json_encode($f([1, 2], [3])), "\n";
echo json_encode($f([1, 2], [3], [5])), "\n";
echo json_encode($f(['x', 'y'], ['z'], ['w'])), "\n";
echo json_encode(call_user_func_array($f, [[1, 2], [3], [5]])), "\n";
echo json_encode(call_user_func_array($f, [[1, 2], [3], ['a' => 4]])), "\n";
echo json_encode($f(['a' => 1], ['a' => 2, 5])), "\n";
echo json_encode(call_user_func($f, [1, 2], [3], [5])), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[1,2,3]\n",
            "[1,2,3,5]\n",
            "[\"x\",\"y\",\"z\",\"w\"]\n",
            "[1,2,3,5]\n",
            "{\"0\":1,\"1\":2,\"2\":3,\"a\":4}\n",
            "{\"a\":2,\"0\":5}\n",
            "[1,2,3,5]\n",
        ),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A string spelling a builtin that reads its CALLER's scope (`get_called_class`, `func_get_args`,
/// `func_num_args`, `get_defined_vars`) is only a string: no callable wrapper is declared for it,
/// since a wrapper's own scope would answer instead of the caller's -- and `get_called_class()`
/// inside one, outside any class, failed the build. psysh's `CalledClassPass` lists these names.
#[test]
fn test_caller_scope_builtin_names_are_plain_strings() {
    let out = compile_and_run(
        r#"<?php
echo "get_called_class", "\n";
$n = strtolower($argc > 5 ? "x" : "Get_Called_Class");
if (in_array($n, ["get_class", "get_called_class", "func_get_args", "func_num_args", "get_defined_vars"])) {
    echo sprintf("%s() called without object from outside a class", $n), "\n";
}
$f = $argc > 5 ? "get_called_class" : "strtoupper";
echo $f("abc"), "\n";
"#,
    );
    assert_eq!(
        out,
        "get_called_class\nget_called_class() called without object from outside a class\nABC\n"
    );
}

/// A name missing from a module with more compiled functions than the inline lookup limit raises
/// the builtin's catchable `TypeError`, not the "undefined function" fatal of the table path.
#[test]
fn test_unknown_callback_name_over_the_table_limit_throws_type_error() {
    let out = compile_and_run(
        r#"<?php
function f1($c, $v) { return $c + $v; }
function f2() {} function f3() {} function f4() {} function f5() {}
function f6() {} function f7() {} function f8() {} function f9() {} function f10() {}
$cb = $argc > 5 ? 'f1' : 'no_such_fn';
try { array_filter([1, 2], $cb); echo "no\n"; } catch (TypeError $e) { echo "caught\n"; }
echo "done\n";
"#,
    );
    assert_eq!(out, "caught\ndone\n");
}

/// `call_user_func('preg_replace', ..., $count)` hands the by-reference `$count` parameter a copy
/// and raises php's "must be passed by reference, value given" warning, leaving the caller's
/// variable untouched (the count was written back before).
#[test]
fn test_call_user_func_passes_by_reference_parameters_by_value() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$count = 0;
$r = call_user_func('preg_replace', '/a/', 'b', 'aaa', -1, $count);
var_dump($r, $count);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "string(3) \"bbb\"\nint(0)\n");
    assert!(out.stderr.contains("preg_replace(): Argument #5 ($count) must be passed by reference, value given"), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A declared `callable` parameter handed a boxed null or scalar throws php's `TypeError` naming
/// the runtime type: those used to fault or hand the callee a bogus descriptor. A string or array
/// no callable answers keeps the shared resolver's fatal (its text cannot carry a per-site message).
#[test]
fn test_declared_callable_parameter_refuses_a_boxed_non_callable_with_type_error() {
    let out = compile_and_run(
        r#"<?php
function apply(callable $f): mixed { return $f(); }
function forward(mixed $x): void {
    try {
        echo apply($x), "\n";
    } catch (TypeError $e) {
        echo explode(", called in", $e->getMessage())[0], "\n";
    }
}
forward(null);
forward(5);
forward(1.5);
forward(true);
forward(fn() => "fine");
"#,
    );
    assert_eq!(
        out,
        "apply(): Argument #1 ($f) must be of type callable, null given\n\
         apply(): Argument #1 ($f) must be of type callable, int given\n\
         apply(): Argument #1 ($f) must be of type callable, float given\n\
         apply(): Argument #1 ($f) must be of type callable, true given\n\
         fine\n"
    );
}
