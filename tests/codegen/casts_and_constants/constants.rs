//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of casts, constants, and introspection constants, including php integer max, php integer min, and m pi.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies `PHP_INT_MAX` constant is correctly substituted at compile time and the
/// resulting binary outputs the maximum 64-bit signed integer value.
/// Fixture: `<?php echo PHP_INT_MAX;` → expects `9223372036854775807`.
#[test]
fn test_php_int_max() {
    let out = compile_and_run("<?php echo PHP_INT_MAX;");
    assert_eq!(out, "9223372036854775807");
}

/// Verifies `PHP_INT_MIN` constant is correctly substituted at compile time and the
/// resulting binary outputs the minimum 64-bit signed integer value.
/// Fixture: `<?php echo PHP_INT_MIN;` → expects `-9223372036854775808`.
#[test]
fn test_php_int_min() {
    let out = compile_and_run("<?php echo PHP_INT_MIN;");
    assert_eq!(out, "-9223372036854775808");
}

/// Verifies `M_PI` math constant is correctly substituted at compile time and the
/// resulting binary outputs the correct float approximation.
/// Fixture: `<?php echo M_PI;` → expects `3.1415926535898`.
#[test]
fn test_m_pi() {
    let out = compile_and_run("<?php echo M_PI;");
    assert_eq!(out, "3.1415926535898");
}

/// Verifies `PHP_FLOAT_MAX` constant is correctly substituted and the resulting binary
/// runs without crash; also verifies `is_float()` returns true for the value.
/// Fixture: `<?php echo is_float(PHP_FLOAT_MAX);` → expects `1`.
#[test]
fn test_php_float_max() {
    let out = compile_and_run("<?php echo is_float(PHP_FLOAT_MAX);");
    assert_eq!(out, "1");
}

/// `constant($name)` resolves a RUNTIME name through the prelude's flat global-constant
/// inventory, including a leading-backslash form and a name only known inside a loop.
#[test]
fn test_dynamic_constant_lookup() {
    let out = compile_and_run(
        r#"<?php
const ELEPHC_DYN_CONST = 41;
$names = ["ELEPHC_DYN_CONST", "PHP_INT_MAX"];
foreach ($names as $name) {
    echo constant($name), ":";
}
echo constant("\\ELEPHC_DYN_CONST"), ":";
function via_param($name) {
    return constant($name);
}
echo via_param("ELEPHC_DYN_CONST");
"#,
    );
    assert_eq!(out, "41:9223372036854775807:41:41");
}

/// The same runtime-name lookup must survive the REAL CLI pipeline, where the reachability
/// scan roots `__elephc_dynamic_constant` from the `constant` builtin rather than from the
/// test harness. This is the production-path regression for the EIR helper edge.
#[test]
fn test_dynamic_constant_lookup_through_cli() {
    let out = compile_cli_file_and_run(
        r#"<?php
const ELEPHC_CLI_DYN_CONST = 73;
$name = "ELEPHC_CLI_" . "DYN_CONST";
echo via_cli($name);
function via_cli(string $name): mixed { return constant($name); }
"#,
        &[],
    );
    assert_eq!(out, "73");
}

/// A namespaced user constant may be named after a predefined constant the lexer tokenizes
/// on its own (`NAN`, `PHP_EOL`). The declaration binds `Demo\NAN`, and the global constant
/// stays reachable through its import. It failed with `Expected constant name after
/// 'const'`. Regression for #834.
#[test]
fn test_namespaced_constant_named_after_a_predefined_constant() {
    let out = compile_and_run(
        r#"<?php
namespace Demo;

use const NAN as PHP_NAN;

const NAN = PHP_NAN;
const PHP_EOL = "<eol>";

var_dump(is_nan(PHP_NAN));
var_dump(\defined('Demo\NAN'));
var_dump(is_nan(\constant('Demo\NAN')));
var_dump(\constant('Demo\PHP_EOL'));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "string(5) \"<eol>\"\n",
        )
    );
}

/// Verifies a runtime-named class constant lookup does not leak per call once the eval bridge is
/// linked (a `call_user_func([static::class, <dynamic>])` site links it): the interpreter used to
/// retain the already-owned box the native bridge returned, stranding a box and its string.
#[test]
fn test_constant_of_runtime_class_name_does_not_leak_with_eval_bridge() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    const FOO = 'foo-a';
    public static function shouldOverflowYears(): bool { return true; }
    public function check(string $unit): bool {
        $u = ucfirst($unit) . 's';
        return call_user_func([static::class, 'shouldOverflow' . $u]);
    }
    public function greet(): string { return constant(static::class . '::' . 'FOO'); }
}
class B extends A { const FOO = 'foo-b'; }
$n = $argc > 1 ? 1 : 200;
for ($i = 0; $i < $n; $i++) {
    $g = (new B)->greet();
}
echo $g, "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "foo-b\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "constant() of a runtime class name leaked: {}",
        out.stderr
    );
}

/// A top-level `define()` after an `if` keeps its value and type in functions declared earlier.
#[test]
fn test_define_after_if_keeps_its_type_in_functions() {
    let out = compile_and_run(
        r#"<?php
function plugin_folder(string $folder): string {
    return ltrim(substr($folder, strlen(PLUGIN_ROOT)), '/') . '|' . gettype(PLUGIN_ROOT);
}
if ($argc > 5) { echo "many\n"; }
define('PLUGIN_ROOT', '/x/plugins');
const PLUGIN_LABEL = 'plugins';
echo plugin_folder(PLUGIN_ROOT . '/akismet'), '|', PLUGIN_LABEL, "\n";
"#,
    );
    assert_eq!(out, "akismet|string|plugins\n");
}

/// A `define()` inside a function, a method or a closure keeps its value and type for a read
/// lowered before it: the read took the syntactic `int` and printed a string's pointer, and an
/// array the defining function released on return was freed under the constant.
#[test]
fn test_define_in_a_function_method_or_closure_keeps_its_type_for_earlier_reads() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function define_in_function(): void
{
    define('D_STR', 'constant-string');
    define('D_FLOAT', 2.5);
    define('D_BOOL', true);
    define('D_ARRAY', [1, 2, 3]);
    define('D_NULL', null);
    $suffix = str_repeat('x', 3);
    define('D_COMPUTED', 'computed-' . $suffix);
}

final class Definer
{
    public function run(): void
    {
        define('M_STR', 'method-string');
        define('M_FLOAT', 0.25);
        define('M_BOOL', false);
    }
}

function read_all(): void
{
    echo D_STR, '|', D_FLOAT, '|', var_export(D_BOOL, true), '|', implode(',', D_ARRAY), '|', var_export(D_NULL, true), "\n";
    echo M_STR, '|', M_FLOAT, '|', var_export(M_BOOL, true), '|', D_COMPUTED, "\n";
    echo C_STR, '|', C_FLOAT, '|', json_encode(C_ARRAY), "\n";
    echo constant('D_STR'), '|', constant('M_FLOAT'), '|', var_export(defined('D_STR'), true), '|', var_export(defined('NEVER_DEFINED'), true), "\n";
}

define_in_function();
(new Definer())->run();
$closure = function (): void {
    define('C_STR', 'closure-string');
    define('C_FLOAT', 1.5);
    define('C_ARRAY', ['a' => 'b']);
};
$closure();
read_all();
echo gettype(D_STR), ' ', gettype(D_FLOAT), ' ', gettype(D_BOOL), ' ', gettype(D_ARRAY), ' ', gettype(D_NULL), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "constant-string|2.5|true|1,2,3|NULL\n\
         method-string|0.25|false|computed-xxx\n\
         closure-string|1.5|{\"a\":\"b\"}\n\
         constant-string|0.25|true|false\n\
         string double boolean array NULL\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `define()`s of one name that disagree on the value's type or value share a boxed Mixed slot, and
/// a read is not folded to the first define: which one ran is a runtime fact.
#[test]
fn test_defines_of_one_name_that_disagree_read_the_one_that_ran() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function show_disagreeing(): void
{
    echo A_U, '|', B_U, '|', C_U, '|', gettype(A_U), '|', gettype(B_U), "\n";
}

if ($argc > 0) {
    define('A_U', 1);
} else {
    define('A_U', 'str');
}
if ($argc > 5) {
    define('B_U', 1.5);
} else {
    define('B_U', 'text-' . str_repeat('y', 2));
}
if ($argc > 5) {
    define('C_U', 10);
} else {
    define('C_U', 20);
}
show_disagreeing();
echo A_U + 1, '|', strlen(B_U), '|', C_U + 1, "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1|text-yy|20|integer|string\n2|7|21\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
