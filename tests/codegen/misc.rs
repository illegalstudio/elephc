//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of misc, including iife returns string, iife returns integer, and empty php file.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

/// Compiles a program whose source begins with a UTF-8 BOM (U+FEFF) before `<?php` and
/// verifies it builds and runs end-to-end, matching editors that emit BOM-prefixed UTF-8.
#[test]
fn test_utf8_bom_prefixed_source_compiles_and_runs() {
    let out = compile_and_run("\u{feff}<?php echo \"hi\";");
    assert_eq!(out, "hi");
}

/// Verifies a top-level `return <expr>;` halts the script and discards the value
/// (PHP only uses a script's return value for includes). Previously this errored
/// as "return values on the EIR backend entry function".
#[test]
fn test_top_level_return_value_halts_and_is_discarded() {
    let out = compile_and_run("<?php echo \"a\"; return 5; echo \"b\";");
    assert_eq!(out, "a");
}

/// Verifies `declare(strict_types=1);` is accepted and compiles as a no-op,
/// so the rest of the program runs normally (elephc is always strict).
#[test]
fn test_declare_strict_types_is_accepted_and_noop() {
    let out = compile_and_run("<?php declare(strict_types=1); echo 1 + 2;");
    assert_eq!(out, "3");
}

/// Verifies the `declare(ticks=1) { ... }` block form runs its body in the
/// enclosing scope.
#[test]
fn test_declare_block_runs_body() {
    let out = compile_and_run("<?php declare(ticks=1) { echo \"ok\"; }");
    assert_eq!(out, "ok");
}

/// Verifies PHP's alternative declare syntax compiles and executes its body.
#[test]
fn test_declare_alternative_syntax_runs_body() {
    let out = compile_and_run("<?php declare(ticks=1): echo \"alternative\"; enddeclare;");
    assert_eq!(out, "alternative");
}

/// Verifies PHP's single-statement declare form compiles and executes that statement.
#[test]
fn test_declare_single_statement_runs_body() {
    let out = compile_and_run("<?php declare(ticks=1) echo \"single\";");
    assert_eq!(out, "single");
}

/// Verifies empty and nested declare bodies preserve normal enclosing-scope execution.
#[test]
fn test_declare_empty_and_nested_bodies() {
    let out = compile_and_run(
        "<?php declare(ticks=1) {} declare(ticks=1): declare(ticks=1) echo \"nested\"; enddeclare;",
    );
    assert_eq!(out, "nested");
}

// --- IIFE (Immediately Invoked Function Expression) ---

/// Compiles an IIFE that returns a string literal and verifies the value is echoed correctly.
#[test]
fn test_iife_returns_string() {
    let out = compile_and_run(
        r#"<?php
$result = (function() { return "hello"; })();
echo $result;
"#,
    );
    assert_eq!(out, "hello");
}

/// Compiles an IIFE with a parameter that doubles its argument and verifies the result is 42.
#[test]
fn test_iife_returns_int() {
    let out = compile_and_run(
        r#"<?php
echo (function($x) { return $x * 2; })(21);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies parenthesized expressions can appear as standalone statements, including object and closure calls.
#[test]
fn test_parenthesized_expression_statements() {
    let out = compile_and_run(
        r#"<?php
class C { function m() { echo "C"; } }
(new C())->m();
(function () { echo "|F"; })();
(1 + 2);
echo "|3";
"#,
    );
    assert_eq!(out, "C|F|3");
}

// --- Empty input / EOF handling ---

/// Compiles a PHP file containing only `<?php\n` and verifies no output is produced.
#[test]
fn test_empty_php_file() {
    let out = compile_and_run("<?php\n");
    assert_eq!(out, "");
}

/// Compiles a PHP file containing only `<?php ` with no code and verifies no output.
#[test]
fn test_only_open_tag() {
    let out = compile_and_run("<?php ");
    assert_eq!(out, "");
}

// --- Syntactic return type inference ---

/// Verifies return type inference for a function that returns mid-do-while loop with an early exit.
/// The fixpoint return type must account for the mid-loop return, not just the post-loop return.
#[test]
fn test_callback_return_from_dowhile() {
    let out = compile_and_run(
        r#"<?php
function find_first($arr) {
    $i = 0;
    do {
        if ($arr[$i] > 5) { return $arr[$i]; }
        $i = $i + 1;
    } while ($i < count($arr));
    return 0;
}
echo find_first([1, 3, 7, 2]);
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies type widening for a function with conditional string/int returns; the declared return
/// type must be wide enough to hold both branches and the string "big" must be returned.
#[test]
fn test_mixed_return_types_widened() {
    let out = compile_and_run(
        r#"<?php
function describe($n) {
    if ($n > 100) { return "big"; }
    if ($n < 0) { return "negative"; }
    return $n;
}
echo describe(200);
"#,
    );
    assert_eq!(out, "big");
}

/// Regression for task b4024b9a: an int and a bool merged by `??`, `?:` or a ternary keep their
/// own PHP types, so an int `0` still echoes `0` and `false` echoes nothing, also when the merge
/// is the source of an `(array)` cast inside an array literal.
#[test]
fn test_merges_keep_int_and_bool_apart() {
    let out = compile_and_run(
        r#"<?php
function coalesce(?int $n, bool $flag): void { echo $n ?? $flag, "|"; }
function choose(bool $first, int $n, bool $flag): void { echo $first ? $n : $flag, "|"; }
coalesce(0, false);
coalesce(2, false);
coalesce(null, true);
coalesce(null, false);
choose(true, 0, true);
choose(false, 0, true);
echo "\n";
function cast_rows(?int $n, bool $flag): void {
    $rows = [(array)($n ?? $flag)];
    echo $rows[0][0], ":", gettype($rows[0][0]), "|";
}
cast_rows(0, false);
cast_rows(null, false);
echo "\n";
"#,
    );
    assert_eq!(out, "0|2|1||0|1|\n0:integer|:boolean|\n");
}

/// Regression for task b4024b9a: an int/bool `??`, `?:` or `match` nested in an outer ternary,
/// match or array literal keeps its boxed result, so `false` is not cast to integer 0 by an
/// enclosing temp or element stamp predicted from the syntactic `int`.
#[test]
fn test_nested_and_literal_merges_keep_int_and_bool_apart() {
    let out = compile_and_run(
        r#"<?php
function pick(bool $take, ?int $n, bool $flag): void {
    $v = $take ? ($n ?? $flag) : 0;
    echo $v, ":", gettype($v), "|";
    $m = match ($take) { true => ($n ?? $flag), default => 0 };
    echo $m, ":", gettype($m), "|";
}
pick(true, null, false);
pick(true, 5, false);
echo "\n";
function rows(?int $n, bool $flag): void {
    $list = [$n ?? $flag];
    echo $list[0], ":", gettype($list[0]), "|";
    $map = ["k" => $n ?? $flag];
    echo $map["k"], ":", gettype($map["k"]), "|";
}
rows(null, false);
rows(4, false);
echo "\n";
function short(int $n, bool $flag): void {
    $list = [$n ?: $flag];
    echo $list[0], ":", gettype($list[0]), "|";
    $map = ["k" => $n ?: $flag];
    echo $map["k"], ":", gettype($map["k"]), "|";
}
short(0, false);
short(7, false);
echo "\n";
$v = [match ($argc) { 1 => 42, default => true }];
echo $v[0], ":", gettype($v[0]);
$w = ["k" => match ($argc) { 1 => 42, default => true }];
echo "|", $w["k"], ":", gettype($w["k"]), "\n";
"#,
    );
    assert_eq!(
        out,
        ":boolean|:boolean|5:integer|5:integer|\n\
         :boolean|:boolean|4:integer|4:integer|\n\
         :boolean|:boolean|7:integer|7:integer|\n\
         42:integer|42:integer\n"
    );
}

/// Regression for task b4024b9a: a `!` arm merged with an int (ternary, match, `?:`) and a bare
/// `!` literal element keep the boolean.
#[test]
fn test_negation_keeps_bool_in_merges_and_literals() {
    let out = compile_and_run(
        r#"<?php
function show(bool $flag): void {
    $v = $flag ? !$flag : 0;
    echo $v, ":", gettype($v), "|";
    $m = match (true) { true => !$flag, default => 0 };
    echo $m, ":", gettype($m), "|";
    $list = [!$flag];
    echo gettype($list[0]), "|";
    $s = !$flag ?: 0;
    echo $s, ":", gettype($s), "\n";
}
show(true);
show(false);
"#,
    );
    assert_eq!(out, ":boolean|:boolean|boolean|0:integer\n0:integer|1:boolean|boolean|1:boolean\n");
}

/// Regression for task b4024b9a: an assignment expression used as a ternary arm or an array
/// literal element is typed from the value it evaluates to, so `($tmp = false)` merged with an
/// int stays `false`, and `[$x = "a", "k" => $y = 2.5]` stores the string and the float instead
/// of their raw words stamped as integers.
#[test]
fn test_assignment_expressions_keep_their_type_in_merges_and_literals() {
    let out = compile_and_run(
        r#"<?php
function show(bool $flag, int $argc): void {
    echo ($argc > 0) ? ($tmp = $flag) : 0, ":";
    echo gettype(($argc > 0) ? ($tmp = $flag) : 0), "|";
    $list = [$tmp = $flag];
    echo $list[0], ":", gettype($list[0]), "|";
    $mixed = [$x = "a", "k" => $y = 2.5];
    echo $mixed[0], ":", $mixed["k"], "\n";
}
show(false, $argc);
"#,
    );
    assert_eq!(out, ":boolean|:boolean|a:2.5\n");
}

/// Verifies null-coalescing a null variable with a string literal default allocates the string
/// and does not evaluate the default eagerly.
#[test]
fn test_null_coalesce_allocates_for_string_default() {
    let out = compile_and_run(
        r#"<?php
function test() {
    $x = null;
    $result = $x ?? "fallback";
    echo $result;
}
test();
"#,
    );
    assert_eq!(out, "fallback");
}

/// Verifies null-coalescing when the left-hand side evaluates to null at runtime (ternary
/// produces null) uses the string default and outputs "fallback".
#[test]
fn test_null_coalesce_runtime_null_to_string_default() {
    let out = compile_and_run(
        r#"<?php
$x = false ? 1 : null;
$result = $x ?? "fallback";
echo $result;
"#,
    );
    assert_eq!(out, "fallback");
}

/// Verifies null-coalescing assignment (`??=`) assigns the right-hand side when the variable
/// is null.
#[test]
fn test_null_coalesce_assignment_assigns_when_null() {
    let out = compile_and_run(
        r#"<?php
$x = null;
$x ??= 7;
echo $x;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies null-coalescing assignment (`??=`) skips the right-hand side when the variable is
/// non-null; the fallback function must not be called.
#[test]
fn test_null_coalesce_assignment_skips_rhs_when_non_null() {
    let out = compile_and_run(
        r#"<?php
function fallback() {
    echo "bad";
    return 99;
}
$x = 5;
$x ??= fallback();
echo $x;
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies null-coalescing assignment with a typed function return keeps the int type when
/// assigned null; the null is discarded and the original value is preserved.
#[test]
fn test_null_coalesce_assignment_literal_null_keeps_non_null_type() {
    let out = compile_and_run(
        r#"<?php
function value(): int {
    return 5;
}
$x = value();
$x ??= null;
echo $x;
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies null-coalescing assignment updates a variable that is null at runtime (ternary
/// produces null) and assigns 9.
#[test]
fn test_null_coalesce_assignment_updates_runtime_null() {
    let out = compile_and_run(
        r#"<?php
$x = false ? 1 : null;
$x ??= 9;
echo $x;
"#,
    );
    assert_eq!(out, "9");
}

/// Verifies null-coalescing assignment leaves a non-null string unchanged.
#[test]
fn test_null_coalesce_assignment_keeps_non_null_string() {
    let out = compile_and_run(
        r#"<?php
$x = "keep";
$x ??= "fallback";
echo $x;
"#,
    );
    assert_eq!(out, "keep");
}

/// Verifies null-coalescing assignment in a for-loop initializer: the ??= runs on the first
/// iteration and the loop then iterates 0, 1, 2.
#[test]
fn test_null_coalesce_assignment_in_for_init() {
    let out = compile_and_run(
        r#"<?php
$i = null;
for ($i ??= 0; $i < 3; $i++) {
    echo $i;
}
"#,
    );
    assert_eq!(out, "012");
}

/// Verifies return type inference for a closure with branches that return different types;
/// the fixpoint return type must account for the branch return.
#[test]
fn test_closure_return_type_from_nested_branch() {
    let out = compile_and_run(
        r#"<?php
$describe = function($n) {
    if ($n > 0) {
        return "positive";
    }
    return 0;
};
$result = $describe(3);
echo $result;
"#,
    );
    assert_eq!(out, "positive");
}

/// Verifies a function call whose result is assigned to a local variable and then echoed
/// produces the correct concatenated string output.
#[test]
fn test_assigned_user_function_call_string_result() {
    let out = compile_and_run(
        r#"<?php
function greet($name) {
    return "Hello, " . $name;
}
function run() {
    $message = greet("World");
    echo $message;
}
run();
"#,
    );
    assert_eq!(out, "Hello, World");
}

/// Verifies a ternary with int/string branches allocates the wider type (string) at runtime
/// when the condition is false.
#[test]
fn test_ternary_allocates_for_wider_type() {
    let out = compile_and_run(
        r#"<?php
function test($flag) {
    $val = $flag ? 42 : "none";
    echo $val;
}
test(false);
"#,
    );
    assert_eq!(out, "none");
}

// --- Superglobals ---

/// Verifies `$_GET` is recognized as a superglobal (no undefined-variable error) and that
/// reading it as an assoc array via null-coalescing works end-to-end.
///
/// Off-web, `$_GET` is seeded as an empty assoc array. `$_GET['x']` on the missing key
/// returns null, and `?? 'none'` yields "none". The primary assertion is that it COMPILES
/// without "Undefined variable: $_GET" — i.e. the superglobal is type-recognized at
/// top level.
#[test]
fn superglobal_get_is_recognized() {
    let out = compile_and_run("<?php $v = $_GET['x'] ?? 'none'; echo $v;");
    assert_eq!(out, "none");
}

/// Regression test: assigning an empty array literal `[]` to a superglobal
/// inside a function body must contextualize as a hash (`AssocArray{Str,
/// Mixed}`), not a scalar `Array(Never)`. Without superglobal type seeding
/// in the lowering env, `local_type("_GET")` fell back to `Mixed` and the
/// store emitted a scalar array into the shared global hash slot, crashing
/// the runtime. The fixture writes `[]` then a string key inside a function
/// and echoes the key back to prove the hash store round-trips.
#[test]
fn superglobal_assign_empty_array_in_function() {
    let out = compile_and_run(
        r#"<?php
function reset_and_set() {
    $_GET = [];
    $_GET['k'] = 'v';
    return $_GET['k'];
}
echo reset_and_set();
"#,
    );
    assert_eq!(out, "v");
}

/// BUG-0 regression: a non-`--web` program reading a superglobal before any
/// fresh assignment must not crash. `env_from_signature`
/// (`src/ir_lower/function.rs`) previously seeded every request superglobal
/// (`$_SERVER`/`$_SESSION`/…) with the fixed `AssocArray{Str, Mixed}` type in
/// EVERY function/main env unconditionally, while `.comm` storage for that
/// shared global slot is reserved only under `--web`
/// (`codegen_ir::block_emit::emit_module`). Off-web, `count($_SERVER)`
/// therefore read a never-initialized (zeroed) global as if it were a live
/// Hash pointer and dereferenced a null pointer (`exit 139`). The seeding
/// (and the `global_alias_type` fallback in `ir_lower::context`) is now
/// gated on the `web` flag threaded from `Module::web`, so a CLI build
/// leaves these names untyped (`Mixed`) instead of assuming initialized
/// storage. `compile_and_run` itself asserts the binary exits successfully,
/// so a regression here fails via that assertion, not just the output check.
///
/// The count was `0` while `$_SERVER` was seeded EMPTY. It now carries what PHP
/// puts there, so the number is the environment's size plus PHP's own keys — and
/// asserting a literal would pin this test to whatever environment happens to run
/// it. What it can still assert is the bug: a number, and a positive one, rather
/// than a crash or a `null` that `count()` refuses.
#[test]
fn bug0_cli_read_of_server_superglobal_before_assignment_does_not_crash() {
    let out = compile_and_run("<?php echo count($_SERVER);");
    let count: i64 = out.parse().unwrap_or_else(|_| panic!("count() answered {out:?}"));
    assert!(count > 0, "a CLI $_SERVER carries the environment: {count}");
}

/// `unset($_SERVER)` must not abandon MORE storage than leaving it alone does.
///
/// The type-level guard for this lives in `test_seeded_superglobal_not_killable`,
/// and it reads `$_GET` now: its observable is a refused RETYPE, which needs an
/// array type, and `$_SERVER` is seeded from `getenv()` and so is `Mixed` —
/// assigning an int to it is accepted, exactly as PHP accepts `$_SERVER = 5;`.
///
/// That leaves the property unobserved for the one superglobal that actually
/// holds heap storage, which is where it matters: a seeded name is not a binding
/// the body created, and lowering that treats `unset` as a kill abandons an
/// `_eir_global_*` slot rather than releasing it.
///
/// It is measured as a DIFFERENCE rather than against a clean heap, because a
/// clean heap is not what this shape produces today: a boxed assoc array from a
/// builtin is not released at exit, and `getdate()` — the sibling this one is
/// modelled on — leaks its 13 blocks the same way (`allocs=15 frees=2`). That is
/// a pre-existing gap in the boxed-assoc release path, not something `unset`
/// causes, and a test asserting `clean` here would be asserting a bug fix nobody
/// has made. What `unset` must not do is add to it.
#[test]
fn unsetting_a_filled_superglobal_abandons_nothing_extra() {
    /// Reads the runtime live-block counter from the workload diagnostics.
    fn live_blocks(stderr: &str) -> i64 {
        stderr
            .lines()
            .find_map(|line| line.split("live_blocks=").nth(1))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok())
            .unwrap_or_else(|| panic!("no live_blocks in: {stderr}"))
    }

    let left_alone = compile_and_run_with_heap_debug(
        r#"<?php
$n = count($_SERVER);
echo $n > 0 ? "filled" : "empty";
"#,
    );
    let unset = compile_and_run_with_heap_debug(
        r#"<?php
$n = count($_SERVER);
unset($_SERVER);
echo $n > 0 ? "filled" : "empty";
"#,
    );

    assert!(left_alone.success && unset.success, "a program failed: {}", unset.stderr);
    assert_eq!(left_alone.stdout, "filled", "the seed did not fill $_SERVER");
    assert_eq!(unset.stdout, "filled");
    assert_eq!(
        live_blocks(&unset.stderr),
        live_blocks(&left_alone.stderr),
        "unset abandoned storage that leaving the name alone releases"
    );
}

/// BUG-0 regression (companion): a non-`--web` program checking `isset()` on
/// `$_SESSION` before any assignment must not crash either. Exercises the
/// same seeded-Hash-vs-uninitialized-storage mismatch as
/// `bug0_cli_read_of_server_superglobal_before_assignment_does_not_crash`,
/// but through `isset()` rather than a builtin call, and for `$_SESSION`
/// (the superglobal the v2 session-support commit was specifically seeding).
#[test]
fn bug0_cli_isset_on_session_superglobal_before_assignment_does_not_crash() {
    let out = compile_and_run(
        r#"<?php
if (isset($_SESSION)) {
    echo "set";
} else {
    echo "unset";
}
"#,
    );
    assert_eq!(out, "unset");
}

/// A CLI build must offer the superglobals PHP's CLI SAPI has already created, as
/// ARRAYS rather than `null`, AND with the contents PHP puts in them. Measured
/// under `php -n`: `$_SERVER` holds the environment plus nine keys of its own,
/// `$_ENV` equals `getenv()`, and `$_GET`/`$_POST`/`$_COOKIE`/`$_FILES` are empty.
///
/// The type was the first half of this — `count()` raises `count(): Argument #1
/// ($value) must be of type Countable|array, null given` on the old `null`. The
/// contents are the second: seeded empty, a program reading `$_SERVER['argv']` or
/// `$_ENV['HOME']` got nothing, and nothing is indistinguishable from unset.
///
/// The written key is read back to show a seeded `$_SERVER` is still an ordinary
/// array afterwards, not a frozen snapshot.
#[test]
fn cli_populated_superglobals_read_as_arrays() {
    let out = compile_and_run(
        r#"<?php
echo is_array($_SERVER) ? "y" : "n";
echo is_array($_GET) ? "y" : "n";
echo is_array($_POST) ? "y" : "n";
echo is_array($_COOKIE) ? "y" : "n";
echo is_array($_FILES) ? "y" : "n";
echo ":", count($_GET);
echo ":", count($_SERVER) > 0 ? "filled" : "empty";
echo ":", array_key_exists("argv", $_SERVER) ? "argv" : "no-argv";
$_SERVER["k"] = "v";
echo ":", $_SERVER["k"];
"#,
    );
    assert_eq!(out, "yyyyy:0:filled:argv:v");
}

/// The other half of the same measurement, and the reason the seeded set is a SUBSET:
///
/// Seeding is driven by MENTION, which is also how PHP itself materializes an auto-global, so
/// the emulation holds in every scope: a closure with no `use`, an arrow function, and a method
/// all see them (`only_the_session_superglobal_stays_unset_in_a_cli_build` covers the top level;
/// `superglobals_reach_every_scope` below covers the rest).
/// `$_SESSION` does not exist until `session_start()`, so seeding all eight superglobals
/// would have made its `isset()` answer true, which PHP does not.
///
/// `$_REQUEST` and `$_ENV` DO exist and are asserted above. They were originally excluded
/// from a probe that read `isset($GLOBALS["_ENV"])`, which answers false: PHP materializes
/// an auto-global when the script MENTIONS IT BY NAME, and a string subscript of `$GLOBALS`
/// is not a mention. Naming them — `isset($_ENV)` — answers true.
#[test]
fn only_the_session_superglobal_stays_unset_in_a_cli_build() {
    let out = compile_and_run(
        r#"<?php
echo isset($_REQUEST) ? "y" : "n";
echo isset($_ENV) ? "y" : "n";
echo isset($_SESSION) ? "y" : "n";
"#,
    );
    assert_eq!(out, "yyn");
}

/// A superglobal is visible in EVERY scope, which is the half a top-level test cannot show.
/// The seeding is driven by MENTION — the same thing that makes PHP materialize an auto-global —
/// so a closure with no `use`, an arrow function and a method all reach them, and a write from
/// inside a function is visible outside it.
#[test]
fn superglobals_reach_every_scope() {
    let out = compile_and_run(
        r#"<?php
echo (function() { return isset($_GET) ? "y" : "n"; })();
echo (fn() => isset($_SERVER) ? "y" : "n")();
function outer() { return (function() { return count($_POST); })(); }
echo outer();
class C { public function m() { return count($_GET); } }
echo (new C())->m();
function w() { $_GET["a"] = 1; }
w();
echo $_GET["a"] ?? "none";
"#,
    );
    assert_eq!(out, "yy001");
}

/// BUG-7 / A1 regression: `PHP_SESSION_DISABLED`/`PHP_SESSION_NONE`/`PHP_SESSION_ACTIVE`
/// are predefined `ext/session` integer constants (`src/types/session_constants.rs`,
/// `SESSION_INT_CONSTANTS`), registered the same way as `JSON_INT_CONSTANTS` at the
/// name-resolver, checker, and prescan sites. A bare reference folds to the literal
/// with zero runtime `define()` calls.
#[test]
fn session_status_int_constants_resolve_to_php_values() {
    let out = compile_and_run(
        "<?php echo PHP_SESSION_DISABLED . PHP_SESSION_NONE . PHP_SESSION_ACTIVE;",
    );
    assert_eq!(out, "012");
}

/// BUG-7 / A1 companion: `defined('PHP_SESSION_NONE')` must fold to `true` at compile
/// time (matching the JSON_INT_CONSTANTS registry mechanism), and the constants must
/// coexist without error alongside the web prelude's existing
/// `if (!defined('PHP_SESSION_NONE')) { define(...); }` guard (removed later by the
/// prelude owner once every consumer relies on the predefined constants). Because
/// `defined()` on a registry-backed name now folds true unconditionally, the guarded
/// `define()` calls become unreachable and never run, so no "Constant already defined"
/// warning can occur across repeated (request-like) executions of the guard.
#[test]
fn session_status_constants_coexist_with_guarded_define() {
    let out = compile_and_run(
        r#"<?php
if (!defined('PHP_SESSION_NONE')) {
    define('PHP_SESSION_DISABLED', 0);
    define('PHP_SESSION_NONE', 1);
    define('PHP_SESSION_ACTIVE', 2);
}
echo PHP_SESSION_DISABLED . PHP_SESSION_NONE . PHP_SESSION_ACTIVE;
echo "|";
var_dump(defined('PHP_SESSION_NONE'));
"#,
    );
    assert_eq!(out, "012|bool(true)\n");
}

/// A2 regression: `SID` is a predefined string constant (deprecated in PHP 8.4+).
/// elephc's session support is cookie-only, matching PHP's own cookie-mode `SID`,
/// so it always resolves to the empty string. Wired via the same ad-hoc
/// single-string-constant pattern as `PHP_OS` (`src/name_resolver/names.rs`
/// early-return + `is_builtin_global_constant`, `src/types/checker/driver/init.rs`,
/// `src/codegen/prescan.rs`).
#[test]
fn sid_constant_resolves_to_empty_string() {
    let out = compile_and_run(r#"<?php echo "[" . SID . "]"; echo "|"; var_dump(defined('SID'));"#);
    assert_eq!(out, "[]|bool(true)\n");
}

/// Verifies a ternary in a function where both branches return strings produces correct output
/// for both positive and non-positive inputs.
#[test]
fn test_ternary_both_branches_in_function() {
    let out = compile_and_run(
        r#"<?php
function label($n) {
    $result = $n > 0 ? "positive" : "zero or negative";
    return $result;
}
echo label(5) . "|" . label(-1);
"#,
    );
    assert_eq!(out, "positive|zero or negative");
}

/// Verifies `constant()` returns the value of a `define()`d or `const`-declared global
/// constant with the constant's own PHP type.
#[test]
fn test_constant_returns_defined_values() {
    let out = compile_and_run(
        r#"<?php
define("FOO", 42);
define("BAR", "hello");
define("BAZ", 3.5);
define("QUX", true);
const CC = 7;
echo constant("FOO"), "|", constant("BAR"), "|", constant("BAZ"), "|", var_export(constant("QUX"), true), "|", constant("CC");
"#,
    );
    assert_eq!(out, "42|hello|3.5|true|7");
}

/// Verifies `constant()` resolves case-insensitively, namespaced, by named argument, and with
/// a leading `\` on the constant NAME itself (PHP looks the global table up either way).
#[test]
fn test_constant_case_insensitive_namespaced_and_named_args() {
    let out = compile_and_run(
        r#"<?php
define("N", 5);
echo CONSTANT("N"), "|", \constant("N"), "|", constant(name: "N"), "|", constant("\\N");
"#,
    );
    assert_eq!(out, "5|5|5|5");
}

/// Verifies `constant()` keeps the referenced constant's PHP type rather than widening to
/// `mixed`, including for the predefined constant surface.
#[test]
fn test_constant_preserves_constant_type() {
    let out = compile_and_run(
        r#"<?php
define("V", 9);
echo gettype(constant("V")), "|", gettype(constant("PHP_EOL")), "|", gettype(constant("M_PI")), "|", constant("PHP_INT_MAX");
"#,
    );
    assert_eq!(out, "integer|string|double|9223372036854775807");
}

/// Verifies `constant()` inside a namespace performs a GLOBAL lookup, so the unqualified and
/// the `\`-qualified call agree.
#[test]
fn test_constant_inside_namespace_is_a_global_lookup() {
    let out = compile_and_run(
        r#"<?php
namespace App;
define("APP_X", 11);
echo constant("APP_X"), "|", \constant("APP_X");
"#,
    );
    assert_eq!(out, "11|11");
}

/// A top-level `$GLOBALS` read projects every initialized global, and recursive merges of
/// colliding object or scalar entries follow PHP's convert-to-array rule.
#[test]
fn globals_array_projects_top_level_values_and_merges_objects() {
    let out = compile_and_run(
        r#"<?php
class GlobalsObject { public int $x = 1; }
$root = new GlobalsObject();
$n = 7;
$merged = array_merge_recursive($GLOBALS, $GLOBALS);
var_dump($merged["root"]);
var_dump($merged["n"]);
var_dump(is_array($GLOBALS), $GLOBALS["n"]);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [\"x\"]=>\n  array(2) {\n    [0]=>\n    int(1)\n    [1]=>\n    int(1)\n  }\n}\narray(2) {\n  [0]=>\n  int(7)\n  [1]=>\n  int(7)\n}\nbool(true)\nint(7)\n"
    );
}

/// A top-level `$GLOBALS['name']` write creates or updates the same local PHP's global
/// `$name` addresses, including a name the checker never saw as a local.
#[test]
fn globals_array_writes_top_level_values() {
    let out = compile_and_run(
        r#"<?php
$GLOBALS["new_global"] = 41;
echo $GLOBALS["new_global"] + 1, "|";
$existing = 1;
$GLOBALS["existing"] = 2;
echo $existing;
"#,
    );
    assert_eq!(out, "42|2");
}

/// A read through `$GLOBALS` never creates the key it looks up, so the top-level projection
/// must not expose a phantom null entry to `array_key_exists` after a missing read.
#[test]
fn globals_array_read_does_not_create_phantom_entry() {
    let out = compile_and_run(
        r#"<?php
$before = array_key_exists("phantom", $GLOBALS);
$value = $GLOBALS["phantom"] ?? null;
$after = array_key_exists("phantom", $GLOBALS);
var_dump($before, $value, $after);
"#,
    );
    assert_eq!(out, "bool(false)
NULL
bool(false)
");
}

/// Program globals live in compile-time-named symbols, so a runtime `$GLOBALS` key cannot
/// address one. Lowering refuses every dynamic read, write, unset and nested-write form instead
/// of silently touching a detached `$GLOBALS` projection.
#[test]
fn globals_array_dynamic_key_is_a_compile_error() {
    for source in [
        r#"<?php $key = "x" . $argv[1]; $GLOBALS[$key] = 1;"#,
        r#"<?php $key = "x" . $argv[1]; echo $GLOBALS[$key];"#,
        r#"<?php $key = "x" . $argv[1]; unset($GLOBALS[$key]);"#,
        r#"<?php $key = "x" . $argv[1]; $GLOBALS[$key][0] = 1;"#,
        r#"<?php $key = "x" . $argv[1]; $alias =& $GLOBALS[$key]; $alias = 1;"#,
    ] {
        let result = std::panic::catch_unwind(|| compile_and_run(source));
        let message = match result {
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
                .unwrap_or_default(),
            Ok(output) => panic!("expected a compile error for {source:?}, got {output:?}"),
        };
        assert!(
            message.contains("Dynamic $GLOBALS keys are not supported"),
            "got: {message}"
        );
    }
}

/// A conditional `global` declaration for a by-reference variable cannot be represented as a
/// switchable local ref-cell, so lowering refuses it instead of silently rebinding the alias.
#[test]
fn conditional_global_by_reference_is_a_compile_error() {
    let result = std::panic::catch_unwind(|| {
        compile_and_run(
            r#"<?php
function f(&$x, $flag) { if ($flag) { global $x; } return $x; }
$g = 1;
echo f($g, true);
"#,
        )
    });
    let message = match result {
        Err(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
            .unwrap_or_default(),
        Ok(output) => panic!("expected a compile error, got {output:?}"),
    };
    assert!(
        message.contains("Conditional global declaration for by-reference variable $x is not supported"),
        "got: {message}"
    );
}

/// A conditional `global` name that becomes a local reference alias later in the body is
/// refused instead of corrupting the prepared ref-cell on the non-global path.
#[test]
fn delayed_reference_alias_on_conditional_global_is_a_compile_error() {
    let result = std::panic::catch_unwind(|| {
        compile_and_run(
            r#"<?php
function f(bool $flag): void {
    $y = "local";
    $x =& $y;
    if ($flag) { global $x; }
    $x = "changed";
    echo "y=$y x=$x\n";
}
$x = "top";
f(false);
f(true);
echo "top=$x\n";
"#,
        )
    });
    let message = match result {
        Err(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
            .unwrap_or_default(),
        Ok(output) => panic!("expected a compile error, got {output:?}"),
    };
    assert!(
        message.contains(
            "Conditional global declaration for by-reference variable $x is not supported"
        ),
        "got: {message}"
    );
}

/// A by-reference closure capture inside an expression is a local reference binding too, so a
/// conditional `global` for the same name is refused rather than silently boxing the alias.
#[test]
fn conditional_global_captured_by_reference_closure_is_a_compile_error() {
    let sources = [
        r#"<?php
function f($flag) { if ($flag) { global $x; } $g = function () use (&$x) { $x = 1; }; $g(); return $x; }
$x = 5;
echo f(true), ' ', $x;
"#,
        r#"<?php
function f($flag) {
    if ($flag) { global $x; }
    $run = function () use (&$x) { $x = 1; };
    call_user_func($run);
    return $x;
}
$x = 5;
echo f(true), ' ', $x;
"#,
    ];
    for source in sources {
        let result = std::panic::catch_unwind(|| compile_and_run(source));
        let message = match result {
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
                .unwrap_or_default(),
            Ok(output) => panic!("expected a compile error for {source:?}, got {output:?}"),
        };
        assert!(
            message.contains(
                "Conditional global declaration for by-reference variable $x is not supported"
            ),
            "got: {message}"
        );
    }
}

/// Ordinary local reference aliasing without a conditional global keeps PHP value semantics.
#[test]
fn local_reference_alias_without_conditional_global_keeps_php_semantics() {
    let out = compile_and_run(
        r#"<?php
function f(): void {
    $y = "local";
    $x =& $y;
    $x = "changed";
    echo "y=$y x=$x\n";
}
f();
"#,
    );
    assert_eq!(out, "y=changed x=changed\n");
}

/// Nested element writes, appends, compound updates and unset through `$GLOBALS['name']`
/// mutate the global array in place instead of a detached projection.
#[test]
fn globals_array_nested_writes_and_unset_mutate_program_storage() {
    let out = compile_and_run(
        r#"<?php
$GLOBALS["a"] = [0, [1]];
$GLOBALS["a"][0] = 2;
$GLOBALS["a"][1][0] = 3;
$GLOBALS["a"][] = 4;
$GLOBALS["a"][0] += 5;
unset($GLOBALS["a"][1]);
var_dump($GLOBALS["a"]);
function f() {
    $GLOBALS["b"] = [0];
    $GLOBALS["b"][0] = 7;
    $GLOBALS["b"][] = 8;
    unset($GLOBALS["b"][0]);
}
f();
var_dump($GLOBALS["b"]);
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  int(7)\n  [2]=>\n  int(4)\n}\narray(1) {\n  [1]=>\n  int(8)\n}\n"
    );
}

/// `$GLOBALS` keys are PHP variable names, not source identifiers: hyphenated, digit-leading,
/// non-ASCII and empty names must round-trip through program-global storage, including across
/// function scopes.
#[test]
fn globals_array_non_identifier_keys_round_trip() {
    let out = compile_and_run(
        r#"<?php
$GLOBALS["a-b"] = 1;
$GLOBALS["1x"] = 2;
$GLOBALS["café"] = 3;
$GLOBALS["a-b"] += 4;
var_dump($GLOBALS["a-b"], $GLOBALS["1x"], $GLOBALS["café"]);
function set_weird_globals() {
    $GLOBALS["a-b"] = 10;
    $GLOBALS["1x"] = 20;
}
function read_weird_globals() {
    return $GLOBALS["a-b"] + $GLOBALS["1x"];
}
set_weird_globals();
var_dump(read_weird_globals());
$GLOBALS[""] = 7;
var_dump($GLOBALS[""]);
"#,
    );
    assert_eq!(out, "int(5)
int(2)
int(3)
int(30)
int(7)
");
}

/// A `$GLOBALS` projection only lists program globals that have actually been defined.
/// A function-scope creation appears after the function runs, and a function-scope projection
/// sees it too; neither side exposes a phantom null entry beforehand.
#[test]
fn globals_array_projection_tracks_written_markers() {
    let out = compile_and_run(
        r#"<?php
function write_ghost() { $GLOBALS["ghost"] = 5; }
function read_ghost() {
    return (isset($GLOBALS["ghost"]) ? "y" : "n") . ":" . ($GLOBALS["ghost"] ?? "none");
}
echo (array_key_exists("ghost", $GLOBALS) ? "y" : "n"),
     (isset($GLOBALS["ghost"]) ? "y" : "n"), "\n";
echo read_ghost(), "\n";
write_ghost();
echo (array_key_exists("ghost", $GLOBALS) ? "y" : "n"),
     (isset($GLOBALS["ghost"]) ? "y" : "n"), "\n";
echo read_ghost(), "\n";
"#,
    );
    assert_eq!(out, "nn\nn:none\nyy\ny:5\n");
}

/// `unset()` removes the program-global binding on both the plain-variable and `$GLOBALS`
/// spellings, and a reference binding creates the key before its first write.
#[test]
fn globals_array_unset_removes_binding_and_reference_binding_creates_it() {
    let out = compile_and_run(
        r#"<?php
function probe_x() { return $GLOBALS["x"] ?? null; }
$x = 1;
echo (array_key_exists("x", $GLOBALS) ? "y" : "n"), "\n";
unset($x);
echo (array_key_exists("x", $GLOBALS) ? "y" : "n"),
     (isset($GLOBALS["x"]) ? "y" : "n"), ":",
     ($GLOBALS["x"] ?? "none"), "\n";
$GLOBALS["u"] = 1;
unset($GLOBALS["u"]);
echo (array_key_exists("u", $GLOBALS) ? "y" : "n"),
     (isset($GLOBALS["u"]) ? "y" : "n"), "\n";
$r =& $GLOBALS["created"];
echo (array_key_exists("created", $GLOBALS) ? "y" : "n"), "\n";
$GLOBALS["null_value"] = null;
echo (array_key_exists("null_value", $GLOBALS) ? "y" : "n"),
     (isset($GLOBALS["null_value"]) ? "y" : "n"), "\n";
"#,
    );
    assert_eq!(out, "y\nnn:none\nnn\ny\nyn\n");
}

/// `global $x` creates the symbol-table entry, and the process entry point marks `argc`/`argv`
/// so a function-scope `$GLOBALS` projection can reach them.
#[test]
fn globals_array_global_declaration_and_process_globals_are_defined() {
    let out = compile_and_run(
        r#"<?php
function f() {
    global $y;
    return (array_key_exists("y", $GLOBALS) ? "y" : "n")
        . ":" . ($GLOBALS["y"] === null ? "null" : "?")
        . ":" . $GLOBALS["argc"];
}
echo f(), "\n";
"#,
    );
    assert_eq!(out, "y:null:1\n");
}

/// A direct read of a never-defined program global emits PHP's `Undefined global variable`
/// warning once; `isset()` and `??` stay silent.
#[test]
fn globals_array_undefined_global_warns_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function read_nope() { return $GLOBALS["nope"]; }
var_dump(read_nope());
var_dump(isset($GLOBALS["nope"]));
var_dump($GLOBALS["nope"] ?? "none");
"#,
    );
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(out.stdout, "NULL\nbool(false)\nstring(4) \"none\"\n");
    assert_eq!(
        out.stderr.matches("Warning: Undefined global variable $nope").count(),
        1,
        "{}",
        out.stderr
    );
}

/// A function-scope `$GLOBALS['name']` read or write addresses the same program storage as
/// the top-level variable, including a name created only by the function.
#[test]
fn globals_array_function_scope_shares_program_storage() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
$y = "hello";
function read_globals() {
    echo $GLOBALS["x"], "|", $GLOBALS["y"], "\n";
}
function write_globals() {
    $GLOBALS["x"] = 5;
    $GLOBALS["y"] = "world";
    $GLOBALS["new"] = 7;
    $result = ($GLOBALS["expr"] = 9);
    echo "r=", $result, "\n";
}
function local_shadow() {
    $x = 100;
    echo "local=", $x, " global=", $GLOBALS["x"], "\n";
    $GLOBALS["x"] = 6;
    echo "local=", $x, " global=", $GLOBALS["x"], "\n";
}
read_globals();
write_globals();
echo $x, "|", $y, "|", $GLOBALS["new"], "|", $GLOBALS["expr"], "\n";
local_shadow();
echo $x, "|", $GLOBALS["x"], "\n";
"#,
    );
    assert_eq!(
        out,
        "1|hello\nr=9\n5|world|7|9\nlocal=100 global=5\nlocal=100 global=6\n6|6\n"
    );
}

/// A local bound with `$local =& $GLOBALS['name']` aliases program storage in both the main
/// frame and a function, including a global created by the alias itself.
#[test]
fn globals_array_reference_aliases_program_storage() {
    let out = compile_and_run(
        r#"<?php
$g = 5;
function alias_globals() {
    $r =& $GLOBALS["g"];
    $r = 7;
    $n =& $GLOBALS["new"];
    $n = 9;
}
alias_globals();
var_dump($g, $GLOBALS["g"], $GLOBALS["new"]);
$local =& $GLOBALS["g"];
$local = 8;
var_dump($g, $GLOBALS["g"]);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nint(7)\nint(9)\nint(8)\nint(8)\n"
    );
}

/// Repeated function-scope `$GLOBALS` writes replace the previous program-global owner
/// without leaking it, including arrays, strings and objects.
#[test]
fn globals_array_function_scope_stores_release_replaced_values() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$x = [1];
function replace_globals() {
    $GLOBALS["x"] = [2, 3];
    $GLOBALS["x"] = "done";
    $GLOBALS["obj"] = new stdClass();
    $GLOBALS["obj"] = null;
}
replace_globals();
replace_globals();
echo $GLOBALS["x"];
"#,
    );
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(out.stdout, "done");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A function-scope write through `$GLOBALS['name']->property` mutates the shared object and
/// its later top-level read sees the same instance.
#[test]
fn globals_array_function_scope_writes_object_properties() {
    let out = compile_and_run(
        r#"<?php
$obj = new stdClass();
function update_globals_object() {
    $GLOBALS["obj"]->p = "hi";
}
update_globals_object();
echo $GLOBALS["obj"]->p, "|", $obj->p, "\n";
"#,
    );
    assert_eq!(out, "hi|hi\n");
}

/// A read before the variable's first store warns and yields null, even though the checker
/// learned the name from a later assignment in the same scope.
#[test]
fn undefined_read_before_first_store_warns_and_reads_null() {
    let out = compile_and_run_with_heap_debug(r#"<?php
echo '[', $value, ']';
$value = 1;
echo '[', $value, ']';
"#);
    assert!(out.success, "stderr={}", out.stderr);
    assert_eq!(out.stdout, "[][1]");
    assert_eq!(out.stderr.matches("Warning: Undefined variable $value").count(), 1, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A displayed warning keeps PHP's leading newline and `in FILE on line N` suffix.
#[test]
fn warning_display_includes_leading_newline_and_location() {
    let out = compile_and_run_with_heap_debug("<?php\n\necho $missing;\n");
    assert!(out.success, "stderr={}", out.stderr);
    let expected = "\nWarning: Undefined variable $missing in ";
    assert!(out.stderr.starts_with(expected), "{}", out.stderr);
    let line = out
        .stderr
        .lines()
        .find(|line| line.contains("Undefined variable $missing"))
        .expect("warning line");
    assert!(line.ends_with("test.php on line 3"), "{}", line);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Null probes silence their root, while offsets, property names and call arguments still warn.
#[test]
fn test_simplexml_followup_null_probe_diagnostics_bundle() {
    let source = r#"<?php
set_error_handler(function(int $level, string $message): bool { echo $message, '|'; return true; });
function followup_key(mixed $value): string { return 'present'; }
function followup_probes(array $values): void {
    var_dump(isset($values[(string)$missingIndex]));
    echo ($values[(string)$missingCoalesce] ?? 7), '|';
    var_dump(isset($values[(string)$missingNested][0]));
    var_dump(isset($values[followup_key($missingArgument)]));
    var_dump(isset($silentRoot));
    echo ($silentRoot ?? 'fallback'), '|';
}
class FollowupProbeObject { public int $present = 1; }
$object = new FollowupProbeObject();
var_dump(isset($object->{(string)$missingProperty}));
followup_probes(['present' => 1]);
restore_error_handler();
"#;
    let expected = concat!(
        "Undefined variable $missingProperty|bool(false)\n",
        "Undefined variable $missingIndex|bool(false)\n",
        "Undefined variable $missingCoalesce|7|",
        "Undefined variable $missingNested|bool(false)\n",
        "Undefined variable $missingArgument|bool(true)\n",
        "bool(false)\nfallback|",
    );
    for optimized in [true, false] {
        let run = || compile_and_run_with_heap_debug(source);
        let out = if optimized { run() } else { without_ir_opt(run) };
        assert!(out.success, "{}", out.stderr);
        assert_eq!(out.stdout, expected, "optimized={optimized}");
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
    }
}
