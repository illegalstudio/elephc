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

/// A typed class constant may name a top-level constant declared later in the file, or one
/// imported with `use const`: PHP evaluates class-constant initializers lazily, on first read,
/// and checks the declared type against the referenced constant's value then (#1827 review).
#[test]
fn test_typed_class_constant_names_a_declared_or_imported_constant() {
    let out = compile_and_run(
        r#"<?php
namespace A { const XV = 5; }
namespace B { use const A\XV; class C { const int Y = XV; } }
namespace {
    class D { const int Z = LATER; }
    const LATER = 7;
    echo B\C::Y, D::Z, "\n";
}
"#,
    );
    assert_eq!(out, "57\n");
}

/// An array-valued top-level constant can back a typed array class constant. The prescan maps
/// an initializer it cannot fold to `Int`, so the declared-type check must not trust that
/// fallback (#1827 review).
#[test]
fn test_typed_array_constant_accepts_a_declared_array_constant() {
    let out = compile_and_run(
        r#"<?php
class C { const array A = LATER; }
const LATER = [1, 2, 3];
echo count(C::A), "\n";
"#,
    );
    assert_eq!(out, "3\n");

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
