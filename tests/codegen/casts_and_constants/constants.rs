//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of casts, constants, and introspection constants, including php integer max, php integer min, and m pi.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Function-first definitions and main-script constants reserve storage for their widest value.
#[test]
fn test_constant_redefinition_shared_storage_keeps_the_widest_value() {
    let source = r#"<?php
function reserve_constants(): void {
    define('CAPACITY_X', 2);
    define('CAPACITY_Y', 3);
    define('CAPACITY_NUMBER', 'ignored');
}
const CAPACITY_X = 'abc';
const CAPACITY_Y = 'def';
const CAPACITY_NUMBER = 42;
reserve_constants();
echo CAPACITY_X, ':', CAPACITY_Y, ':', CAPACITY_NUMBER;
"#;
    let dir = std::env::temp_dir().join(format!(
        "elephc_constant_capacity_{}_{:?}", std::process::id(), std::thread::current().id(),
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let (asm, _, _) = compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    for name in ["CAPACITY_X", "CAPACITY_Y", "CAPACITY_NUMBER"] {
        let symbol = elephc::names::ir_global_symbol(&elephc::names::constant_storage_name(name));
        assert!(asm.contains(&format!(".comm {symbol}, 16,")),
            "{name}: every wide declaration must fit in the shared slot");
    }
    std::fs::remove_dir_all(&dir).unwrap();

    let out = compile_and_run_capture(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "abc:def:42", "{}", out.stderr);
    for name in ["CAPACITY_X", "CAPACITY_Y", "CAPACITY_NUMBER"] {
        assert_eq!(out.stderr.matches(&format!("Constant {name} already defined")).count(), 1,
            "{}", out.stderr);
    }
}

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

/// Redefining a constant keeps its first value and warns where the second declaration runs,
/// whichever of `const` and `define()` spells either one: `define()` then returns false. A
/// constant PHP predefines (`NAN`) warns on its first user declaration. A namespaced name
/// prints its namespace lowercased, as PHP stores it. Expected output measured on PHP 8.5.10.
/// Regression for #1482.
#[test]
fn test_constant_redefinition_warns_and_keeps_the_first_value() {
    let out = compile_and_run_capture(
        r#"<?php
namespace App {
    const X = 1;
    const X = 5;
    function f() { return X; }
    echo f(), " ", \defined('App\X') ? "d" : "n", "\n";
}
namespace {
    const FOO = 1;
    const FOO = 2;
    var_dump(FOO, constant("FOO"));
    define('BAR', 1);
    define('BAR', 2);
    define('BAZ', 1);
    const BAZ = 3;
    const QUX = 4;
    var_dump(BAR, BAZ, define('QUX', 5), QUX);
    const NAN = 1;
    var_dump(is_nan(NAN));
}
"#,
    );
    assert!(out.success, "program exited non-zero: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "1 d\nint(1)\nint(1)\nint(1)\nint(1)\nbool(false)\nint(4)\nbool(true)\n"
    );
    // Each redefinition warns once; the display appends the file/line location, so
    // assert per-warning counts rather than an exact stderr concatenation.
    for warning in [
        "Warning: Constant app\\X already defined",
        "Warning: Constant FOO already defined",
        "Warning: Constant BAR already defined",
        "Warning: Constant BAZ already defined",
        "Warning: Constant QUX already defined",
        "Warning: Constant NAN already defined",
    ] {
        assert_eq!(out.stderr.matches(warning).count(), 1, "{warning}: {}", out.stderr);
    }
    assert_eq!(out.stderr.matches("Warning: Constant").count(), 6, "{}", out.stderr);
}

/// Namespace aliases share a guard while basename case remains significant.
#[test]
fn test_constant_redefinition_namespace_identity_matches_php() {
    let out = compile_and_run_with_heap_debug(r#"<?php
namespace App { const X = 1; }
namespace {
 var_dump(define('app\X', 2));
 var_dump(define('APP\x', 3));
 var_dump(define('aPP\X', 4));
 echo App\X, ":", app\x, "\n";
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(true)\nbool(false)\n1:3\n");
    assert_eq!(out.stderr.matches("Warning: Constant app\\X already defined").count(), 2, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Leading separators in definitions remain distinct; a fetch removes exactly one.
#[test]
fn test_constant_redefinition_literal_root_separators_match_php() {
    let out = compile_and_run_with_heap_debug(r#"<?php
const FOO = 4;
var_dump(define("\\FOO", 5));
var_dump(define("\\\\FOO", 6));
echo constant("FOO"), ":", constant("\\FOO"), ":", constant("\\\\FOO"), ":", constant("\\\\\\FOO"), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(true)\n4:4:5:6\n");
    assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A separator-prefixed name does not redefine the similarly spelled predefined constant.
#[test]
fn test_constant_redefinition_prefixed_predefined_name_is_distinct() {
    let out = compile_and_run_with_heap_debug(r#"<?php
var_dump(define("\\NAN", 9));
var_dump(define("\\NAN", 10));
echo constant("\\\\NAN"), ":", is_nan(NAN) ? "nan" : "other", "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(false)\n9:nan\n");
    assert!(out.stderr.contains("Warning: Constant \\NAN already defined"), "{}", out.stderr);
    assert_eq!(out.stderr.matches("Warning:").count(), 1, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Native eval shares AOT constant identity while retaining literal registration separators.
#[test]
fn test_constant_redefinition_aot_eval_identity_matches_php() {
    let out = compile_and_run_capture(r#"<?php
namespace App { const X = 1; }
namespace {
 const FOO = 4;
 eval("var_dump(define(\"app\\\\X\", 2)); var_dump(define(\"\\\\FOO\", 5)); echo constant(\"APP\\\\X\"), \":\", constant(\"FOO\"), \":\", constant(\"\\\\FOO\"), \":\", constant(\"\\\\\\\\FOO\"), \"\\n\";");
}
"#);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(true)\n1:4:4:5\n");
    assert!(out.stderr.contains("Warning: Constant app\\X already defined"), "{}", out.stderr);
    assert_eq!(out.stderr.matches("Warning:").count(), 1, "{}", out.stderr);
    // Fresh dynamic eval-constant storage has independent retained-cell cleanup; this checks identity.
}

/// A query for two separators cannot resolve an unprefixed definition by stripping them all.
#[test]
fn test_constant_redefinition_defined_removes_only_one_root_separator() {
    let out = compile_and_run_with_heap_debug(r#"<?php
const FOO = 4;
var_dump(defined("FOO"), defined("\\FOO"), defined("\\\\FOO"));
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(true)\nbool(false)\n");
    assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Public inventories keep the first declaration's spelling across namespace-alias redefinitions.
#[test]
fn test_constant_redefinition_inventory_preserves_first_spelling() {
    let out = compile_and_run_with_heap_debug(r#"<?php
namespace App { const X = 1; }
namespace {
 define('app\X', 2);
 $all = get_defined_constants(true);
 var_dump($all["user"]["App\X"], isset($all["user"]["app\X"]));
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "int(1)\nbool(false)\n");
    assert_eq!(out.stderr.matches("Warning: Constant app\\X already defined").count(), 1, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A conditional `define()` and a later `const` of the same name arbitrate at runtime on the
/// define() flag's storage tag: the fetch reloads the slot with the type the winning
/// declaration actually stored, so a skipped branch lets the `const` string through while a
/// taken branch keeps the define()'s int and warns. Expected output measured on PHP 8.5.10.
/// Regression for the Greptile P1 "constant read uses wrong type" on the prescan read map.
#[test]
fn test_conditional_define_fetch_reloads_the_winning_declaration_type() {
    let runs = compile_and_run_capture_per_argv(
        r#"<?php
$c = isset($argv[1]);
$c ? define('X', 1) : null;
const X = 'abc';
echo X, "|";
var_dump(X);
var_dump(defined('X'));
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "abc|string(3) \"abc\"\nbool(true)\n");
    assert_eq!(runs[0].stderr.matches("Warning: Constant").count(), 0, "{}", runs[0].stderr);
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "1|int(1)\nbool(true)\n");
    assert_eq!(
        runs[1].stderr.matches("Warning: Constant X already defined").count(),
        1,
        "{}",
        runs[1].stderr
    );
}

/// Every scalar storage tag reloads with its own type: float, bool and null defines each keep
/// their own var_dump shape against a later `const` string, on both argv arms. Measured on
/// PHP 8.5.10.
#[test]
fn test_conditional_define_scalar_matrix_uses_each_winning_type() {
    let runs = compile_and_run_capture_per_argv(
        r#"<?php
$c = isset($argv[1]);
$c ? define('F', 1.5) : null;
const F = 'abc';
$c ? define('B', true) : null;
const B = 'abc';
$c ? define('N', null) : null;
const N = 'abc';
var_dump(F, B, N);
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "string(3) \"abc\"\nstring(3) \"abc\"\nstring(3) \"abc\"\n");
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "float(1.5)\nbool(true)\nNULL\n");
    assert_eq!(runs[1].stderr.matches("Warning: Constant").count(), 3, "{}", runs[1].stderr);
}

/// A tagged-scalar union (`?int`) define writes the tagged-scalar tag; the fetch reloads the
/// payload/tag pair and boxes from the runtime tag register, so both the null and the int
/// payload print correctly against a later `const` string. Measured on PHP 8.5.10.
#[test]
fn test_conditional_define_tagged_scalar_union_reloads_both_payloads() {
    let runs = compile_and_run_capture_per_argv(
        r#"<?php
$c = isset($argv[1]);
$v = isset($argv[2]) ? 7 : null;
$c ? define('X', $v) : null;
const X = 'abc';
var_dump(X);
"#,
        &[&[], &["take"], &["take", "payload"]],
    );
    assert_eq!(runs.len(), 3);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "string(3) \"abc\"\n");
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "NULL\n");
    assert!(runs[2].success, "{}", runs[2].stderr);
    assert_eq!(runs[2].stdout, "int(7)\n");
    for run in &runs[1..] {
        assert_eq!(run.stderr.matches("Warning: Constant X already defined").count(), 1, "{}", run.stderr);
    }
}

/// A temporary array define keeps its value after the call frame releases its operand owner:
/// the slot retains the payload, the skipped arm raises PHP's undefined-constant Error, and
/// the taken arm prints the array. `defined()` answers a normalized bool even though the
/// flag word carries the storage tag, so a strict `=== true` comparison holds. Measured on
/// PHP 8.5.10.
#[test]
fn test_conditional_define_array_payload_survives_the_call_frame() {
    let runs = compile_and_run_capture_per_argv(
        r#"<?php
$c = isset($argv[1]);
$c ? define('X', [1, 2]) : null;
var_dump(defined('X'));
var_dump(defined('X') === true);
try { var_dump(X); } catch (Error $e) { echo "Caught: ", $e->getMessage(), "\n"; }
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "bool(false)\nbool(false)\nCaught: Undefined constant \"X\"\n");
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(
        runs[1].stdout,
        "bool(true)\nbool(true)\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n"
    );
}

/// An associative array define reloads through the dynamic container boxer, which reads the
/// payload's runtime heap kind (hash) instead of stamping an indexed-array tag, and arbitrates
/// against a later `const` int. Measured on PHP 8.5.10.
#[test]
fn test_conditional_define_assoc_array_reloads_through_its_heap_kind() {
    let runs = compile_and_run_capture_per_argv(
        r#"<?php
$c = isset($argv[1]);
$c ? define('X', ['k' => 1]) : null;
const X = 42;
var_dump(X);
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "int(42)\n");
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "array(1) {\n  [\"k\"]=>\n  int(1)\n}\n");
    assert_eq!(runs[1].stderr.matches("Warning: Constant X already defined").count(), 1, "{}", runs[1].stderr);
}

/// A temporary object define keeps its value after the call frame releases its operand owner
/// and arbitrates against a later `const` string on both argv arms. Measured on PHP 8.5.10.
#[test]
fn test_conditional_define_object_payload_survives_the_call_frame() {
    let runs = compile_and_run_capture_per_argv(
        r#"<?php
class P { public $a = 1; }
$c = isset($argv[1]);
$c ? define('X', new P()) : null;
const X = 'abc';
try { var_dump(X); } catch (Error $e) { echo "Caught: ", $e->getMessage(), "\n"; }
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "string(3) \"abc\"\n");
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "object(P)#1 (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
    assert_eq!(runs[1].stderr.matches("Warning: Constant X already defined").count(), 1, "{}", runs[1].stderr);
}

/// A destructor reached during the shutdown global cleanup still sees a runtime-arbitrated
/// constant defined and readable, because the constant slots release only after every other
/// cleanup ran its destructors (php-src keeps the constant table registered until after the
/// request's destructors). Expected output measured on PHP 8.5.10. Regression for the
/// Greptile P1 "Constants released before cleanup ends" on the release ordering.
#[test]
fn test_conditional_define_constant_stays_defined_during_later_destructors() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
class Q {
    function __destruct() {
        echo "Q:", var_export(defined('X'), true), ":";
        if (defined('X')) { echo X->a, "\n"; } else { echo "undefined\n"; }
    }
}
class P { public $a = 7; function __destruct() { echo "P\n"; } }
$GLOBALS['q'] = new Q();
$c = isset($argv[1]);
$c ? define('X', new P()) : null;
echo "end\n";
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "end\nQ:false:undefined\n");
    assert!(runs[0].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[0].stderr);
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "end\nQ:true:7\nP\n");
    assert!(runs[1].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[1].stderr);
}

/// A define() attempted from a shutdown destructor hits the duplicate guard while the
/// constant table is still registered: it warns and answers false instead of succeeding
/// against a cleared flag and leaking the retained payload. Expected output measured on
/// PHP 8.5.10 (the warning text carries the fixture path, so only its stable prefix is
/// counted). Regression for the Greptile P1 "Constants released before cleanup ends".
#[test]
fn test_conditional_define_redefine_during_shutdown_destructor_hits_duplicate_guard() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
class P2 { function __destruct() { echo "P2\n"; } }
class Q {
    function __destruct() {
        $r = define('X', new P2());
        echo "Q:", var_export($r, true), "\n";
    }
}
class P { function __destruct() { echo "P\n"; } }
$GLOBALS['q'] = new Q();
$c = isset($argv[1]);
$c ? define('X', new P()) : null;
echo "end\n";
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "end\nQ:true\nP2\n");
    assert!(runs[0].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[0].stderr);
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "end\nP2\nQ:false\nP\n");
    assert_eq!(runs[1].stderr.matches("Warning: Constant X already defined").count(), 1, "{}", runs[1].stderr);
    assert!(runs[1].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[1].stderr);
}

/// A destructor the constant-slot release runs can still write a global: the repeated global
/// sweep after the release collects the late write, so the stashed object is destroyed and
/// the heap-debug summary stays clean, as php-src collects such writes in its symbol-table
/// cleanup that follows every destructor. Expected output measured on PHP 8.5.10.
#[test]
fn test_conditional_define_destructor_late_global_write_is_collected() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
class P {
    public $a = 5;
    function __destruct() { $GLOBALS['saved'] = X; echo "P:", $GLOBALS['saved']->a, "\n"; }
}
$c = isset($argv[1]);
$c ? define('X', new P()) : null;
echo "end\n";
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "end\n");
    assert!(runs[0].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[0].stderr);
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(runs[1].stdout, "end\nP:5\n");
    assert!(runs[1].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[1].stderr);
}

/// With two object-valued conditional constants, the destructor pass runs every destructor
/// while all define flags are still set and every payload is still alive, so a destructor
/// reading the other constant sees it defined and valid, and a define() it attempts hits the
/// duplicate guard instead of succeeding against a cleared flag and leaking the retained
/// payload — the php-src shutdown order, where the constant table outlives every destructor.
/// Expected output measured on PHP 8.5.10. Regression for the Greptile P1 "Constants
/// disappear during destruction" on the release loop ordering.
#[test]
fn test_conditional_define_two_constants_stay_visible_to_each_others_destructors() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
class PA { function __destruct() { echo "PA dtor\n"; } }
class PA2 { function __destruct() { echo "PA2 dtor\n"; } }
class PB {
    function __destruct() {
        echo "PB dtor: defined(A)=", var_export(defined('A'), true), "\n";
        if (defined('A')) { echo "PB reads A ok\n"; }
        $r = define('A', new PA2());
        echo "PB redefine A: ", var_export($r, true), "\n";
    }
}
$c = isset($argv[1]);
$c ? define('A', new PA()) : null;
$c ? define('B', new PB()) : null;
echo "end\n";
"#,
        &[&[], &["take"]],
    );
    assert_eq!(runs.len(), 2);
    assert!(runs[0].success, "{}", runs[0].stderr);
    assert_eq!(runs[0].stdout, "end\n");
    assert!(runs[0].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[0].stderr);
    assert!(runs[1].success, "{}", runs[1].stderr);
    assert_eq!(
        runs[1].stdout,
        "end\nPA dtor\nPB dtor: defined(A)=true\nPB reads A ok\nPA2 dtor\nPB redefine A: false\n"
    );
    assert_eq!(runs[1].stderr.matches("Warning: Constant A already defined").count(), 1, "{}", runs[1].stderr);
    assert!(runs[1].stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", runs[1].stderr);
}
