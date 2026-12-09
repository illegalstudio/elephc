//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of misc, including iife returns string, iife returns integer, and empty php file.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

/// Verifies the one-argument assertion form returns true or throws a catchable AssertionError.
#[test]
fn test_assert_one_argument_success_and_failure() {
    let out = compile_and_run(
        r#"<?php
var_dump(assert(true));
try {
    assert(false);
} catch (AssertionError $error) {
    echo get_class($error), ':', $error->getMessage();
}
"#,
    );
    assert_eq!(out, "bool(true)\nAssertionError:assertion failed");
}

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

/// Assigning a whole array to a superglobal is legal PHP, and the array need not already have
/// the hash shape the program's request storage uses.
///
/// `Request::overrideGlobals()` is the shape, verbatim in structure: five superglobals taken
/// from a method's `array` return, then `$_REQUEST = [[]]` and an `array_merge` spread over it.
/// Each of those was `cannot reassign $_GET from array<string, mixed> to array<mixed>` — the
/// merge treated the superglobal as an ordinary local binding, and the widening arm refuses it
/// for the right reason (this frame does not own that storage). A superglobal assignment does
/// neither: it stores INTO the storage, whose type nothing about the assignment can change.
#[test]
fn superglobal_assigned_a_runtime_array_keeps_the_program_storage_type() {
    let out = compile_and_run(
        r#"<?php
function bag(int $n): array { return ["q" => "v" . $n]; }
class R { public function overrideGlobals(int $n): void { $_GET = bag($n); $_SERVER = bag($n); $_REQUEST = [[]]; $_REQUEST[] = $_GET; $_REQUEST = array_merge(...$_REQUEST); } }
(new R())->overrideGlobals($argc);
function read() { return $_GET["q"]; }
echo $_GET["q"], "|", $_SERVER["q"], "|", $_REQUEST["q"], "|", read();
"#,
    );
    assert_eq!(out, "v1|v1|v1|v1");
}

/// The INDEXED half of the same rule: the value has to be converted on the way in, because every
/// reader of the superglobal's symbol dereferences it as a hash.
///
/// The conversion already existed for an array LITERAL. A call's `array<mixed>` reaches the same
/// store, and keeping its indexed pointer would publish it through a symbol nothing reads that
/// way — so the conversion is now driven by the target being program storage rather than by the
/// syntax of the value. PHP's own keys survive it: `0` and `1`, in order.
#[test]
fn superglobal_assigned_a_runtime_indexed_array_becomes_a_hash() {
    let out = compile_and_run(
        r#"<?php
function listOf(int $n): array { return ["x" . $n, "y"]; }
$_GET = listOf($argc);
echo $_GET[0], "|", $_GET[1], "|", \count($_GET), "|", \implode(",", \array_keys($_GET));
"#,
    );
    assert_eq!(out, "x1|y|2|0,1");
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

/// `defined()` on a name only a `define()` creates answers whether that define has RUN: a guard
/// inside a function called twice defines once and never warns, and a define in a branch that
/// was not taken leaves the name undefined. Both used to fold at compile time -- to `false`
/// before the define in source order and `true` after it, whatever actually executed.
#[test]
fn defined_reads_whether_a_define_ran() {
    let out = compile_and_run_capture(
        r#"<?php
function guard(): string {
    $before = defined('GUARDED_TWICE') ? 'y' : 'n';
    if (!defined('GUARDED_TWICE')) {
        define('GUARDED_TWICE', 1);
    }
    return $before;
}
echo guard(), guard(), GUARDED_TWICE, "|";
if ($argc > 50) {
    define('NEVER_TAKEN', 1);
}
echo defined('NEVER_TAKEN') ? 'y' : 'n';
"#,
    );
    assert_eq!(out.stdout, "ny1|n");
    assert!(!out.stderr.contains("already defined"), "{}", out.stderr);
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

/// Verifies `defined()` accepts a runtime string and probes both present and absent names.
#[test]
fn test_defined_accepts_dynamic_constant_names() {
    let out = compile_and_run(
        r#"<?php
const PRESENT_DYNAMIC_NAME = 42;
$present = 'PRESENT_' . 'DYNAMIC_NAME';
$missing = strtolower('MISSING_DYNAMIC_NAME');
echo defined($present) ? 'Y' : 'N';
echo defined($missing) ? 'Y' : 'N';
"#,
    );
    assert_eq!(out, "YN");
}

/// Verifies `PHP_WINDOWS_VERSION_*` are undefined off Windows, as php says: `defined()` answers
/// false for a literal, a runtime name and inside eval, a Windows-only branch that reads them
/// still compiles, and a read throws `Undefined constant`. They were defined as `0` on every
/// target, so `\defined('PHP_WINDOWS_VERSION_BUILD')` -- Composer's `Platform::isWindows()` --
/// answered true on macOS.
#[test]
fn test_windows_version_constants_are_undefined_off_windows() {
    let out = compile_and_run(
        r#"<?php
function windowsBuild(): string {
    if ('\\' === DIRECTORY_SEPARATOR) {
        return PHP_WINDOWS_VERSION_MAJOR . '.' . PHP_WINDOWS_VERSION_BUILD;
    }
    return 'posix';
}
var_dump(defined('PHP_WINDOWS_VERSION_BUILD'));
$name = 'PHP_WINDOWS_VERSION_' . 'MINOR';
var_dump(defined($name));
var_dump(eval('return defined("PHP_WINDOWS_VERSION_MAJOR");'));
echo windowsBuild(), "\n";
try {
    echo PHP_WINDOWS_VERSION_BUILD, "\n";
} catch (\Error $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
try {
    echo constant('PHP_WINDOWS_VERSION_MAJOR'), "\n";
} catch (\Error $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nbool(false)\nposix\n\
         Error: Undefined constant \"PHP_WINDOWS_VERSION_BUILD\"\n\
         Error: Undefined constant \"PHP_WINDOWS_VERSION_MAJOR\"\n"
    );
}

/// Verifies a read of a constant nothing defines compiles and throws php's `Error: Undefined
/// constant` when it runs: behind a `defined()` guard it is never reached, a bare statement read
/// is kept for its throw, and an unqualified name in a namespace reports the namespaced spelling.
/// The read was a compile error, so `\defined('X') && X` -- a common library guard -- refused the
/// whole program.
#[test]
fn test_undefined_constant_read_compiles_and_throws_at_runtime() {
    let out = compile_and_run(
        r#"<?php
namespace App;
function win(): bool { return \defined('SOME_UNKNOWN_CONST') && SOME_UNKNOWN_CONST >= 10; }
var_dump(win());
if (\defined('OTHER_UNKNOWN')) { echo OTHER_UNKNOWN, "\n"; } else { echo "absent\n"; }
try { echo \constant('THIRD_UNKNOWN'); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { BARE_UNKNOWN; } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $x = \FOURTH_UNKNOWN; echo "unreached\n"; } catch (\Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nabsent\n\
         Error: Undefined constant \"THIRD_UNKNOWN\"\n\
         Error: Undefined constant \"App\\BARE_UNKNOWN\"\n\
         Undefined constant \"FOURTH_UNKNOWN\"\n"
    );
}

/// Verifies `strlen()` of an array is php's run-time `TypeError`, not a compile error: the program
/// stays compiled and the Error is thrown when the call runs (php -n prints the same message).
#[test]
fn test_strlen_of_an_array_throws_a_type_error_at_run_time() {
    let out = compile_and_run(
        r#"<?php
try { echo strlen([]); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "TypeError: strlen(): Argument #1 ($string) must be of type string, array given\nend\n"
    );
}

/// Verifies class constant lookup stays case-sensitive instead of compensating for keyword
/// token folding with a case-insensitive semantic fallback: `C::match` for `const Match` is php's
/// run-time `Undefined constant` Error (the program formerly failed to compile).
#[test]
fn test_error_keyword_class_constant_access_with_wrong_case() {
    let out = compile_and_run(
        r#"<?php
class C { const Match = 1; }
try { echo C::match; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo C::Match, "\n";
"#,
    );
    assert_eq!(out, "Error: Undefined constant C::match\n1\n");
}

/// Verifies builtin keyword-named constants also require their exact declared spelling: the wrong
/// case is php's run-time `Undefined constant` Error, not a compile error.
#[test]
fn test_error_builtin_keyword_constant_access_with_wrong_case() {
    let out = compile_and_run(
        r#"<?php
try { echo RegexIterator::match; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo RegexIterator::MATCH, "\n";
"#,
    );
    assert_eq!(out, "Error: Undefined constant RegexIterator::match\n0\n");
}

/// Verifies an undefined class constant widens only its own read to `mixed`: a defined constant
/// keeps its precise type, so `C::A + 1` stays an int add and `C::S . 'x'` a string concat.
#[test]
fn test_defined_class_constant_keeps_its_precise_type_beside_an_undefined_one() {
    let out = compile_and_run(
        r#"<?php
class C { const A = 41; const S = "s"; const F = 1.5; }
var_dump(C::A + 1, C::S . "x", C::F * 2);
try { var_dump(C::MISSING + 1); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "int(42)\nstring(2) \"sx\"\nfloat(3)\nUndefined constant C::MISSING\n");
}


/// Verifies a statically undefined class constant never refuses the program: php binds it when the
/// fetch executes, so a read behind `defined('C::X') &&` or in an unexecuted branch is loadable
/// (the Symfony `Normalizer` polyfill reads `\Normalizer::NONE` this way), and an executed read
/// throws `Error: Undefined constant C::X`, also through a user class and a `self::` receiver.
#[test]
fn test_undefined_class_constant_is_a_run_time_error_not_a_compile_error() {
    let out = compile_and_run(
        r#"<?php
class Nz { const A = 1;
  public static function f($form) {
    switch ($form) {
      case self::A: return "a";
      default:
        if (\defined("Nz::NONE") && \Nz::NONE == $form) { return "none"; }
        return "other";
    }
  }
  public static function g() { return self::MISSING; }
}
echo Nz::f(5), Nz::f(1), "\n";
try { echo Nz::NONE; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { Nz::g(); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
if ($argc > 5) { echo Nz::NEVER; }
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "othera\nError: Undefined constant Nz::NONE\nError: Undefined constant Nz::MISSING\nend\n"
    );
}

/// Verifies the builtin `Normalizer` class has no `NONE` constant (php 8 dropped it), so the
/// polyfill's `defined('Normalizer::NONE')` guard is false and the read behind it is never made.
#[test]
fn test_builtin_normalizer_has_no_none_constant_guard() {
    // The builtin Normalizer links the managed ICU package; skip locally when it is absent
    // (CI sets ELEPHC_TEST_REQUIRE_INTL_NATIVE, which turns absence into a failure).
    if !intl_native::host_supported() || intl_native::skip("test_builtin_normalizer_has_no_none_constant_guard") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
var_dump(defined('Normalizer::NONE'));
if (defined('Normalizer::NONE') && \Normalizer::NONE == $argc) { echo "none\n"; }
try { echo \Normalizer::NONE; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "bool(false)\nError: Undefined constant Normalizer::NONE\n");
}

/// Verifies `constant('Class::NAME')` reads class constants, interface constants and enum cases
/// at run time, with php's messages for a missing constant and a missing class. Monolog's
/// `Logger::toMonologLevel()` builds the name as `Level::class . '::' . ucfirst($name)`, which was
/// a compile error for a literal and `Undefined constant "Level::Debug"` for a runtime name.
#[test]
fn test_constant_reads_class_constants_and_enum_cases_by_name() {
    let out = compile_and_run(
        r#"<?php
enum L: int { case A = 1; const P = "p"; }
class C { const X = 3.5; }
interface I { const Z = "iz"; }
foreach (["L::A", "L::P", "L::B", "C::X", "C::Y", "Nope::X", "I::Z"] as $n) {
    try { var_dump(constant($n)); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
var_dump(constant("L::A") === L::A, constant("C::X"));
$k = $argc > 5 ? "B" : "A";
var_dump(constant(L::class . "::" . $k)->value);
"#,
    );
    assert_eq!(
        out,
        "enum(L::A)\nstring(1) \"p\"\nError: Undefined constant L::B\nfloat(3.5)\n\
         Error: Undefined constant C::Y\nError: Class \"Nope\" not found\nstring(2) \"iz\"\n\
         bool(true)\nfloat(3.5)\nint(1)\n"
    );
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

/// Verifies `constant()` resolves a runtime-computed global name through the emitted registry.
#[test]
fn test_constant_accepts_dynamic_global_name() {
    let out = compile_and_run(
        r#"<?php
const RUNTIME_CONSTANT_NAME = "resolved";
$prefix = "RUNTIME_";
$name = $prefix . "CONSTANT_NAME";
echo constant($name);
"#,
    );
    assert_eq!(out, "resolved");
}

/// `assert($x)` inside a namespace falls back to the global function like any other builtin.
/// The resolver only knew the fallback for registry builtins, and `assert()` is served by a
/// prelude, so the call stayed `A\assert` and died with "Call to undefined function A\assert()".
#[test]
fn test_assert_in_a_namespace_resolves_to_the_global_function() {
    let out = compile_and_run(
        r#"<?php
namespace A;

class K {
    public function f(?object $o): int {
        assert($o instanceof \stdClass);
        return 1;
    }
}
function g($x) { assert($x); return 2; }
echo (new K())->f(new \stdClass()), g(true), "\n";
try {
    g(false);
} catch (\AssertionError $error) {
    echo get_class($error), "\n";
}
try {
    (new K())->f(null);
} catch (\AssertionError $error) {
    echo get_class($error), "\n";
}
"#,
    );
    assert_eq!(out, "12\nAssertionError\nAssertionError\n");
}

/// Checks a heap-debug run's stdout and its shared "leak summary: clean" verdict.
fn assert_ran_clean(out: &ProgramOutput, expected_stdout: &str) {
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected_stdout);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// A property store through an `instanceof`-narrowed untyped parameter retained the unboxed
/// receiver and never released it, leaking the object once per call.
#[test]
fn test_property_store_through_instanceof_narrowed_parameter_does_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class X { public $p; }
class Y { public $v = 3; }
function once($n, $v) {
    if ($n instanceof X) {
        $n->p = $v;
    }
    return $n->p->v;
}
$sum = 0;
for ($i = 0; $i < 300; $i++) {
    $sum += once(new X(), new Y());
}
echo $sum, "\n";
"#,
    );
    assert_ran_clean(&out, "900\n");
}

/// `$local->a->b = $x` left the owned read of `$local->a` unreleased after the store.
#[test]
fn test_chained_property_store_does_not_leak_the_intermediate_read() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class B { public $b; public $v = 4; }
class A { public $a; }
function once() {
    $l = new A();
    $l->a = new B();
    $l->a->b = new B();
    return $l->a->b->v;
}
$sum = 0;
for ($i = 0; $i < 300; $i++) {
    $sum += once();
}
echo $sum, "\n";
"#,
    );
    assert_ran_clean(&out, "1200\n");
}

/// `array_pop()`/`array_shift()` on a local widened to a boxed slot, a `while` condition that
/// first assigns its own variable, and `unset($obj->arr[$k])` each dropped one owner.
#[test]
fn test_array_pop_shift_loop_condition_and_property_element_unset_do_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class O { public $v = 1; }
class H { public $arr = []; }
function popMixed($which) {
    if ($which == 1) {
        $u = [new O(), new O(), new O()];
        $t = array_pop($u);
        return $t->v + count($u);
    }
    if ($which == 2) {
        $u = ['k' => new O()];
        return count($u);
    }
    return 0;
}
function shiftMixed($which) {
    if ($which == 1) {
        $u = [new O(), new O(), new O()];
        $t = array_shift($u);
        return $t->v + count($u);
    }
    if ($which == 2) {
        $u = ['k' => new O()];
        return count($u);
    }
    return 0;
}
function drain() {
    $stack = [new O(), new O()];
    $n = 0;
    while (($item = array_pop($stack)) !== null) {
        $n += $item->v;
    }
    return $n;
}
function unsetElement() {
    $h = new H();
    $h->arr = ['a' => new O(), 'b' => new O()];
    unset($h->arr['a']);
    return count($h->arr);
}
$sum = 0;
for ($i = 0; $i < 200; $i++) {
    $sum += popMixed(1) + shiftMixed(1) + drain() + unsetElement();
}
echo $sum, "\n";
"#,
    );
    assert_ran_clean(&out, "1800\n");
}

/// A nullable typed property read passed to an object parameter (narrowing guard) or to a
/// `?Box` parameter (forwarding guard) kept the property read's boxed copy alive, whether or
/// not the callee rewrote the same property.
#[test]
fn test_nullable_property_read_passed_as_argument_does_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Box { public $q = 2; }
class Holder {
    public ?Box $tp = null;
    public function run() {
        $this->tp = new Box();
        return $this->take($this->tp);
    }
    public function take(?Box $v) {
        $this->tp = null;
        return $v->q;
    }
}
function useBox(Box $v) { return $v->q; }
function keep(?Box $v) { return $v->q; }
function once() {
    $h = new Holder();
    $h->tp = new Box();
    $n = useBox($h->tp) + keep($h->tp);
    return $n + $h->run();
}
$sum = 0;
for ($i = 0; $i < 300; $i++) {
    $sum += once();
}
echo $sum, "\n";
"#,
    );
    assert_ran_clean(&out, "1800\n");
}

/// `isset($this->p[$k])` over a typed property still uninitialized is false, not php's read error,
/// and the same holds when the property would hold an `ArrayAccess` object. Symfony's
/// `FormValidator::$resolvedGroups` is that shape: every form submission reached it.
#[test]
fn isset_of_an_offset_on_an_uninitialized_property_is_false() {
    let out = compile_and_run(
        r#"<?php
class V {
    private \SplObjectStorage $groups;
    private array $list;
    public function probe(object $o): array {
        return [isset($this->groups[$o]), isset($this->list['k'])];
    }
    public function fill(object $o): void {
        $this->groups = new \SplObjectStorage();
        $this->groups[$o] = 1;
    }
}
$v = new V;
$o = new stdClass;
echo json_encode($v->probe($o));
$v->fill($o);
echo json_encode($v->probe($o));
"#,
    );
    assert_eq!(out, "[false,false][true,false]");
}

/// php's lazy initialization: a constructor unsets a typed property, `__get` fills it on first
/// read and `__isset` answers meanwhile. Symfony's `Constraint::$groups` is that shape, and the
/// read goes through `$this`, a class receiver and an `object` receiver alike.
#[test]
fn a_typed_property_emptied_by_unset_is_read_through_magic_get() {
    let out = compile_and_run(
        r#"<?php
class Lazy {
    public ?array $groups = null;
    public function __construct(?array $groups = null) {
        unset($this->groups);
        if (null !== $groups) {
            $this->groups = $groups;
        }
    }
    public function __get(string $option): mixed {
        echo "get($option) ";
        $this->groups = ['Default'];
        return $this->groups;
    }
    public function __isset(string $option): bool {
        echo "isset($option) ";
        return true;
    }
    public function first(): string {
        return $this->groups[0];
    }
}
class Blank extends Lazy {}
function viaObject(object $o): array { return $o->groups; }
echo json_encode((new Blank())->groups), "\n";
echo json_encode((new Blank(['X']))->groups), "\n";
echo (new Blank())->first(), "\n";
echo json_encode(viaObject(new Blank())), "\n";
echo json_encode(isset((new Blank())->groups)), "\n";
$read = new Blank();
$read->groups;
echo json_encode($read->groups), "\n";
"#,
    );
    assert_eq!(
        out,
        "get(groups) [\"Default\"]\n[\"X\"]\nget(groups) Default\nget(groups) [\"Default\"]\n\
         isset(groups) true\nget(groups) [\"Default\"]\n"
    );
}

/// A typed property nothing unsets keeps php's `Error`, `__get` or not.
#[test]
fn a_typed_property_never_unset_is_not_read_through_magic_get() {
    let out = compile_and_run(
        r#"<?php
class Plain {
    public array $groups;
    public function __get(string $option): mixed { return ['magic']; }
}
try {
    echo json_encode((new Plain())->groups), "\n";
} catch (Error $e) {
    echo get_class($e), "\n";
}
"#,
    );
    assert_eq!(out, "Error\n");
}

/// Every link of a quiet fetch is quiet: an element a typed array does not hold is null for
/// `empty()`, `isset()` and `??`, past further properties too. Doctrine's `UnitOfWork` asks
/// `empty($class->fieldMappings[$name]->enumType)` for association names on every flush.
#[test]
fn a_quiet_fetch_of_a_property_of_a_missing_element_stays_quiet() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $message) { echo "raised: $message\n"; return true; });
class M { public ?string $type = null; public array $list = []; }
class Meta { public array $mappings = []; }
$meta = new Meta;
$meta->mappings['a'] = new M;
$meta->mappings['b'] = new M;
$meta->mappings['b']->type = 'T';
foreach (['a', 'b', 'missing'] as $name) {
    echo json_encode([
        empty($meta->mappings[$name]->type),
        isset($meta->mappings[$name]->type),
        $meta->mappings[$name]->type ?? 'default',
        empty($meta->mappings[$name]->list['x']),
    ]), "\n";
}
$list = ['x' => new M];
echo json_encode([
    empty($list['y']->type),
    empty($list['y']->list),
    isset($list['y']->list),
    $list['y']->type ?? 'default',
    empty($list['y']->a->b),
]), "\n";
"#,
    );
    assert_eq!(
        out,
        "[true,false,\"default\",true]\n[false,true,\"T\",true]\n\
         [true,false,\"default\",true]\n[true,true,false,\"default\",true]\n"
    );
}

/// `foreach` and `count()` over a value typed by an interface that inherits `Traversable` and
/// `Countable` ask the run-time object. A property walk found nothing there, so every violation
/// of Symfony's `ConstraintViolationListInterface` vanished and every form validated.
#[test]
fn an_interface_inheriting_traversable_iterates_and_counts_the_object() {
    let out = compile_and_run(
        r#"<?php
interface Lst extends Traversable, Countable {}
class L implements IteratorAggregate, Lst {
    private array $v = [1, 2];
    public function count(): int { return count($this->v); }
    public function getIterator(): Iterator { return new ArrayIterator($this->v); }
}
function make(): Lst { return new L; }
function viaObject(object $o): int { return count($o); }
$list = make();
echo count($list), viaObject($list), ':';
foreach ($list as $x) { echo $x; }
"#,
    );
    assert_eq!(out, "22:12");
}

/// php keeps the internal pointer in the array, so it moves across calls on a `$this` property:
/// Symfony's `FormErrorIterator` is a `next($this->errors)` loop, which never ended here. The
/// cursor stays compiler storage, and a new array starts over.
#[test]
fn the_array_pointer_of_a_property_survives_between_calls() {
    let out = compile_and_run(
        r#"<?php
class It implements Iterator {
    private array $errors;
    public function __construct(array $errors) { $this->errors = $errors; }
    public function current(): mixed { return current($this->errors); }
    public function next(): void { next($this->errors); }
    public function key(): mixed { return key($this->errors); }
    public function valid(): bool { return null !== key($this->errors); }
    public function rewind(): void { reset($this->errors); }
    public function replace(array $with): mixed { $this->errors = $with; return key($this->errors); }
}
$it = new It(['a', 'b']);
$seen = 0;
foreach ($it as $k => $v) {
    echo $k, $v, ' ';
    if (++$seen > 3) { echo 'RUNAWAY'; break; }
}
$it->rewind();
$it->next();
echo $it->replace(['x' => 1]), ' ';
print_r($it);
echo json_encode(get_object_vars($it)), serialize($it), count((array) $it);
"#,
    );
    assert_eq!(
        out,
        "0a 1b x It Object\n(\n    [errors:It:private] => Array\n        (\n            [x] => 1\n        )\n\n)\n\
         []O:2:\"It\":1:{s:10:\"\0It\0errors\";a:1:{s:1:\"x\";i:1;}}1"
    );
}

/// A call by name is checked like a direct one: null into a non-nullable declared parameter is
/// php's `TypeError`, which Symfony's `PropertyAccessor` turns into the form's error.
#[test]
fn a_call_by_name_refuses_null_for_a_declared_parameter() {
    let out = compile_and_run(
        r#"<?php
class D {}
class P {
    public function setD(D $d): void { echo "entered\n"; }
    public function setS(string $s): void { echo "entered\n"; }
    public function setN(?D $d): void { echo "nullable\n"; }
}
$p = new P;
foreach (['setD', 'setS', 'setN'] as $m) {
    try {
        $p->$m(null);
    } catch (TypeError $e) {
        echo strstr($e->getMessage(), 'Argument'), "\n";
    }
}
$p->setD(new D);
"#,
    );
    let refusals: Vec<&str> = out.lines().map(|line| line.split(", called in").next().unwrap()).collect();
    assert_eq!(
        refusals,
        [
            "Argument #1 ($d) must be of type D, null given",
            "Argument #1 ($s) must be of type string, null given",
            "nullable",
            "entered",
        ]
    );
}

/// `(array)` skips an uninitialized property whose slot is a reference cell, where the marker
/// lives in the cell: Symfony's deep clone reaches it on every entity the form rejects.
#[test]
fn an_object_cast_skips_an_uninitialized_reference_slot() {
    let out = compile_and_run(
        r#"<?php
class R {
    public array $list;
    public string $set = 'x';
    public function refs(): array { return [&$this->list]; }
}
function make(): R { return new R; }
echo json_encode((array) make());
"#,
    );
    assert_eq!(out, "{\"set\":\"x\"}");
}

/// An `ArrayAccess` read answers `offsetGet()`'s value in an associative literal too: the literal
/// was typed by the syntactic guess, `int`, and every string read back as `0`.
#[test]
fn an_assoc_literal_keeps_the_value_offset_get_answers() {
    let out = compile_and_run(
        r#"<?php
class Opt implements ArrayAccess {
    private array $d = ['name' => 'first', 'n' => 5];
    public function offsetExists(mixed $o): bool { return isset($this->d[$o]); }
    public function offsetGet(mixed $o): mixed { return $this->d[$o]; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
function typed(Opt $o): array { return ['k' => $o['name'], 'n' => $o['n']]; }
$map = static fn (ArrayAccess $o) => ['.' => $o['name']];
echo json_encode([typed(new Opt), $map(new Opt)]);
"#,
    );
    assert_eq!(out, "[{\"k\":\"first\",\"n\":5},{\".\":\"first\"}]");
}

/// A `TypeError` a call by name raises is an ordinary Throwable: `getPrevious()` answers null,
/// where a stale layout made the chain Symfony's listeners walk fault on a wild pointer.
#[test]
fn a_call_by_name_type_error_is_a_complete_throwable() {
    let out = compile_and_run(
        r#"<?php
class D {}
class P { public function set(D $d): void {} }
$p = new P;
$m = 'set';
try {
    $p->$m(null);
} catch (TypeError $e) {
    var_dump($e->getPrevious());
    echo get_class(new RuntimeException('wrapped', 0, $e)->getPrevious()), ' ', $e->getCode(), "\n";
}
"#,
    );
    assert_eq!(out, "NULL\nTypeError 0\n");
}

/// A call by name's `TypeError` has a trace, which Symfony's `PropertyAccessor` needs to turn it
/// into the error the form reports.
#[test]
fn a_call_by_name_type_error_records_its_trace() {
    let out = compile_and_run(
        r#"<?php
class D {}
class P { public function set(D $d): void {} }
function write(object $o, string $m): void {
    try {
        $o->$m(null);
    } catch (TypeError $e) {
        echo count($e->getTrace()) > 0 ? "trace" : "empty";
    }
}
write(new P, 'set');
"#,
    );
    assert_eq!(out, "trace");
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

/// A warning displayed on stderr keeps php's `in FILE on line N` suffix and, as php does with
/// `display_errors=stderr`, has no framing newline (stdout display adds it).
#[test]
fn warning_display_includes_leading_newline_and_location() {
    // php CLI's `display_errors=1` shows the diagnostic on stdout, behind the leading newline.
    elephc::codegen::set_ini_overrides(vec![("display_errors".to_string(), "1".to_string())]);
    let out = compile_and_run_with_heap_debug("<?php\n\necho $missing;\n");
    elephc::codegen::set_ini_overrides(Vec::new());
    assert!(out.success, "stderr={}", out.stderr);
    let expected = "\nWarning: Undefined variable $missing in ";
    assert!(out.stdout.starts_with(expected), "{}", out.stdout);
    let line = out
        .stdout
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
