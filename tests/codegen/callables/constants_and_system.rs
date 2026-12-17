//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of callables constants and system, including const integer, const string, and const float.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures compile to native binaries while malformed or fatal cases assert captured failures.

use crate::support::*;

/// Verifies unresolved direct calls compile and fail only when reached, before argument effects.
#[test]
fn test_unresolved_direct_function_is_late_bound_generically() {
    let out = compile_and_run(
        r#"<?php
try {
    Vendor\Package\missing_function(print 'evaluated');
} catch (Error $error) {
    echo $error->getMessage();
}
"#,
    );
    assert_eq!(out, "Call to undefined function Vendor\\Package\\missing_function()");
}

// Compiles PHP `source` to a native binary, expects it to fail at runtime,
// and returns the captured stderr. The temporary directory is cleaned up regardless
// of success or failure.
/// Provides the Compile and run expect runtime error helper used by the constants and system module.
fn compile_and_run_expect_runtime_error(source: &str) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, _runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let stderr = assemble_and_run_expect_failure(
        &user_asm,
        get_runtime_obj(),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    let _ = fs::remove_dir_all(&dir);
    stderr
}

// --- Constants (const / define) ---

// Tests `const MAX = 100; echo MAX;` compiles and outputs "100".
/// Verifies that const integer.
#[test]
fn test_const_int() {
    let out = compile_and_run("<?php\nconst MAX = 100;\necho MAX;\n");
    assert_eq!(out, "100");
}

// Tests `const GREETING = "hello"; echo GREETING;` compiles and outputs "hello".
/// Verifies that const string.
#[test]
fn test_const_string() {
    let out = compile_and_run("<?php\nconst GREETING = \"hello\";\necho GREETING;\n");
    assert_eq!(out, "hello");
}

// Tests `const PI = 3.14; echo PI;` compiles and outputs "3.14".
/// Verifies that const float.
#[test]
fn test_const_float() {
    let out = compile_and_run("<?php\nconst PI = 3.14;\necho PI;\n");
    assert_eq!(out, "3.14");
}

// Tests `const DEBUG = true; echo DEBUG;` compiles and outputs "1" (PHP boolean true coercion).
/// Verifies that const boolean.
#[test]
fn test_const_bool() {
    let out = compile_and_run("<?php\nconst DEBUG = true;\necho DEBUG;\n");
    assert_eq!(out, "1");
}

// Tests `define("MAX_SIZE", 256); echo MAX_SIZE;` compiles and outputs "256".
/// Verifies that define integer.
#[test]
fn test_define_int() {
    let out = compile_and_run("<?php\ndefine(\"MAX_SIZE\", 256);\necho MAX_SIZE;\n");
    assert_eq!(out, "256");
}

// Tests `define("APP_NAME", "elephc"); echo APP_NAME;` compiles and outputs "elephc".
/// Verifies that define string.
#[test]
fn test_define_string() {
    let out = compile_and_run("<?php\ndefine(\"APP_NAME\", \"elephc\");\necho APP_NAME;\n");
    assert_eq!(out, "elephc");
}

// Tests `define()` returns `true` and the constant is usable: `echo define(...)` outputs "1",
// and echoing the constant name outputs its value.
/// Verifies that define returns true.
#[test]
fn test_define_returns_true() {
    let out = compile_and_run("<?php\necho define(\"FEATURE_ON\", true);\necho FEATURE_ON;\n");
    assert_eq!(out, "11");
}

// Tests that `@define(...)` suppresses the duplicate-constant warning.
// `DUPLICATE_CONST` is defined twice, the second call is wrapped with `@`,
// and the program must not emit a Warning to stderr.
/// Verifies that error control suppresses duplicate define warning.
#[test]
fn test_error_control_suppresses_duplicate_define_warning() {
    let out = compile_and_run_capture(
        "<?php\ndefine(\"DUPLICATE_CONST\", 1);\necho @define(\"DUPLICATE_CONST\", 2) ? \"bad\" : \"ok\";\necho DUPLICATE_CONST;\n",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ok1");
    assert_eq!(out.stderr, "");
}

// Tests that a duplicate `define()` call without `@` emits a PHP warning at runtime.
// The second `define("DUPLICATE_WARN", 2)` returns `false`, so "ok" is echoed,
// and stderr must contain "Warning: define()".
/// Verifies that duplicate define emits runtime warning.
#[test]
fn test_duplicate_define_emits_runtime_warning() {
    let out = compile_and_run_capture(
        "<?php\ndefine(\"DUPLICATE_WARN\", 1);\necho define(\"DUPLICATE_WARN\", 2) ? \"bad\" : \"ok\";\necho DUPLICATE_WARN;\n",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ok1");
    assert!(
        out.stderr.contains("Warning: define()"),
        "expected duplicate define warning, got stderr={}",
        out.stderr
    );
}

// Tests that `define()` checks for duplicate names at runtime (not compile time).
// `once()` is called twice; the first call defines `RUNTIME_DUPLICATE` and returns `true`,
// the second call (suppressed with `@`) returns `false`. No warning is emitted.
/// Verifies that define duplicate is checked at runtime.
#[test]
fn test_define_duplicate_is_checked_at_runtime() {
    let out = compile_and_run_capture(
        "<?php\nfunction once() { return define(\"RUNTIME_DUPLICATE\", 1); }\necho once() ? \"T\" : \"F\";\necho @once() ? \"T\" : \"F\";\necho RUNTIME_DUPLICATE;\n",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "TF1");
    assert_eq!(out.stderr, "");
}

// Tests that two `const` declarations can be used together in an expression:
// `const X = 10; const Y = 20; echo X + Y;` outputs "30".
/// Verifies that const in expression.
#[test]
fn test_const_in_expression() {
    let out = compile_and_run("<?php\nconst X = 10;\nconst Y = 20;\necho X + Y;\n");
    assert_eq!(out, "30");
}

// Tests that a `const` declared at the top level is visible inside a function:
// `const LIMIT = 42; function test() { echo LIMIT; } test();` outputs "42".
/// Verifies that const in function.
#[test]
fn test_const_in_function() {
    let out =
        compile_and_run("<?php\nconst LIMIT = 42;\nfunction test() { echo LIMIT; }\ntest();\n");
    assert_eq!(out, "42");
}

// Tests that a `define()` call at the top level is visible inside a function:
// `define("RATE", 100); function show() { echo RATE; } show();` outputs "100".
/// Verifies that define in function.
#[test]
fn test_define_in_function() {
    let out =
        compile_and_run("<?php\ndefine(\"RATE\", 100);\nfunction show() { echo RATE; }\nshow();\n");
    assert_eq!(out, "100");
}

// Tests that a `const` string can be used with the concatenation operator:
// `const PREFIX = "hello"; echo PREFIX . " world";` outputs "hello world".
/// Verifies that const concat.
#[test]
fn test_const_concat() {
    let out = compile_and_run("<?php\nconst PREFIX = \"hello\";\necho PREFIX . \" world\";\n");
    assert_eq!(out, "hello world");
}

/// Predefined core and extension constants resolve through the global fallback in a namespace.
#[test]
fn test_predefined_standard_constants_in_namespace() {
    let out = compile_and_run(
        r#"<?php
namespace Example;
echo UPLOAD_ERR_NO_FILE, '|';
echo PHP_QUERY_RFC3986, '|';
echo PHP_OUTPUT_HANDLER_REMOVABLE, '|';
echo LIBXML_COMPACT, '|';
echo LIBXML_ERR_WARNING, '|';
echo T_START_HEREDOC, '|';
echo T_WHITESPACE, '|';
echo T_COMMENT, '|';
echo DATE_RFC2822;
"#,
    );
    assert_eq!(out, "4|2|64|65536|1|398|397|392|D, d M Y H:i:s O");
}

/// Verifies a file-scope `const` declarator list declares every name, in order (issue #1142).
///
/// `const A = 1, B = A + 1, C = "c";` was a parse error (`Expected ';'`). Each declarator is its
/// own constant, so `B` reads the `A` declared before it and a function body sees the list like
/// any other top-level constant. Reference PHP 8.5 prints `12c|20`.
#[test]
fn test_file_scope_const_declarator_list_declares_every_name() {
    let out = compile_and_run(
        "<?php\nconst A = 1, B = A + 1, C = \"c\";\nfunction scaled() { return B * 10; }\necho A, B, C, \"|\", scaled();\n",
    );
    assert_eq!(out, "12c|20");
}

/// Verifies a namespaced declarator list declares NAMESPACED constants, in both namespace
/// spellings.
///
/// The first program names its constants after a predefined one (`E_ALL`): an unqualified read
/// inside the namespace must find `App\E_ALL`, which only happens when name resolution collected
/// every constant of the list as a namespace symbol, while `\E_ALL` still reads PHP's own.
/// Reference PHP 8.5 prints `7|8|8|30719` and `1-10`.
#[test]
fn test_namespaced_const_declarator_lists_declare_namespaced_constants() {
    let out = compile_and_run(
        "<?php\nnamespace App;\nconst E_ALL = 7, E_NEXT = E_ALL + 1;\necho E_ALL, \"|\", E_NEXT, \"|\", \\App\\E_NEXT, \"|\", \\E_ALL;\n",
    );
    assert_eq!(out, "7|8|8|30719");
    let out = compile_and_run(
        "<?php\nnamespace Shop {\n    const MIN = 1, MAX = MIN + 9;\n}\nnamespace {\n    echo \\Shop\\MIN, \"-\", \\Shop\\MAX;\n}\n",
    );
    assert_eq!(out, "1-10");
}

// --- List unpacking ---

// Tests `[$a, $b, $c] = [10, 20, 30]; echo $a . " " . $b . " " . $c;` outputs "10 20 30".
/// Verifies that list unpack integer.
#[test]
fn test_list_unpack_int() {
    let out = compile_and_run(
        "<?php\n[$a, $b, $c] = [10, 20, 30];\necho $a . \" \" . $b . \" \" . $c;\n",
    );
    assert_eq!(out, "10 20 30");
}

// Tests `[$x, $y] = ["hello", "world"]; echo $x . " " . $y;` outputs "hello world".
/// Verifies that list unpack string.
#[test]
fn test_list_unpack_string() {
    let out = compile_and_run("<?php\n[$x, $y] = [\"hello\", \"world\"];\necho $x . \" \" . $y;\n");
    assert_eq!(out, "hello world");
}

// Tests unpacking from a variable array: `$arr = [1, 2, 3]; [$a, $b, $c] = $arr;`
// outputs "1 2 3".
/// Verifies that list unpack from variable.
#[test]
fn test_list_unpack_from_variable() {
    let out = compile_and_run(
        "<?php\n$arr = [1, 2, 3];\n[$a, $b, $c] = $arr;\necho $a . \" \" . $b . \" \" . $c;\n",
    );
    assert_eq!(out, "1 2 3");
}

// Tests `[$first, $second] = [42, 99]; echo $first + $second;` outputs "141".
/// Verifies that list unpack two vars.
#[test]
fn test_list_unpack_two_vars() {
    let out = compile_and_run("<?php\n[$first, $second] = [42, 99];\necho $first + $second;\n");
    assert_eq!(out, "141");
}

// Tests skipped entries in list unpacking: `[$first, , $third,] = [10, 20, 30];`
// outputs "10 30". Commas without a variable name discard that element.
/// Verifies that list unpack skipped entries.
#[test]
fn test_list_unpack_skipped_entries() {
    let out = compile_and_run(
        "<?php\n[$first, , $third,] = [10, 20, 30];\necho $first . \" \" . $third;\n",
    );
    assert_eq!(out, "10 30");
}

// Tests nested list patterns: `[[$a, $b], [$c, $d]] = [[1, 2], [3, 4]];`
// outputs "1234".
/// Verifies that list unpack nested patterns.
#[test]
fn test_list_unpack_nested_patterns() {
    let out = compile_and_run(
        "<?php\n[[$a, $b], [$c, $d]] = [[1, 2], [3, 4]];\necho $a . $b . $c . $d;\n",
    );
    assert_eq!(out, "1234");
}

// Tests nested list with a heterogeneous inner array:
// `[[$a, $b], $c] = [[10, 20], 30];` outputs "10:20:30\n".
/// Verifies that list unpack nested pattern from heterogeneous array.
#[test]
fn test_list_unpack_nested_pattern_from_heterogeneous_array() {
    let out = compile_and_run(
        "<?php\n[[$a, $b], $c] = [[10, 20], 30];\necho $a . \":\" . $b . \":\" . $c;\necho \"\\n\";\n",
    );
    assert_eq!(out, "10:20:30\n");
}

// Tests list unpacking with associative keys:
// `["name" => $name, "id" => $id] = ["id" => 7, "name" => "Ada"];` outputs "7:Ada".
/// Verifies that list unpack associative keys.
#[test]
fn test_list_unpack_associative_keys() {
    let out = compile_and_run(
        "<?php\n[\"name\" => $name, \"id\" => $id] = [\"id\" => 7, \"name\" => \"Ada\"];\necho $id . \":\" . $name;\n",
    );
    assert_eq!(out, "7:Ada");
}

// Tests list unpacking with an associative key and a trailing comma is accepted:
// `["id" => $id,] = ["id" => 7];` outputs "7".
/// Verifies that list unpack associative keys allow trailing comma.
#[test]
fn test_list_unpack_associative_keys_allow_trailing_comma() {
    let out = compile_and_run("<?php\n[\"id\" => $id,] = [\"id\" => 7];\necho $id;\n");
    assert_eq!(out, "7");
}

// Tests that a variable key expression can be used as an associative key in list unpacking:
// `$key = "id"; [$key => $id] = ["id" => 7];` outputs "7".
/// Verifies that list unpack dynamic associative key.
#[test]
fn test_list_unpack_dynamic_associative_key() {
    let out = compile_and_run(
        "<?php\n$key = \"id\";\n[$key => $id] = [\"id\" => 7];\necho $id;\n",
    );
    assert_eq!(out, "7");
}

// Tests the legacy `list()` syntax with skipped entries:
// `list($a, , $c) = [1, 2, 3];` outputs "13".
/// Verifies that list construct unpack with skipped entries.
#[test]
fn test_list_construct_unpack_with_skipped_entries() {
    let out = compile_and_run("<?php\nlist($a, , $c) = [1, 2, 3];\necho $a . $c;\n");
    assert_eq!(out, "13");
}

// Tests that list unpacking can target array-index mutations:
// `$items = [0]; [$items[0], $items[]] = [5, 6];` outputs "5 6".
/// Verifies that list unpack array append target.
#[test]
fn test_list_unpack_array_append_target() {
    let out = compile_and_run(
        "<?php\n$items = [0];\n[$items[0], $items[]] = [5, 6];\necho $items[0] . \" \" . $items[1];\n",
    );
    assert_eq!(out, "5 6");
}

// Tests that list unpacking can target an object property:
// `[$box->x] = [42];` where `$box = new Box();` outputs "42".
/// Verifies that list unpack object property target.
#[test]
fn test_list_unpack_object_property_target() {
    let out = compile_and_run(
        "<?php\nclass Box { public int $x = 0; }\n$box = new Box();\n[$box->x] = [42];\necho $box->x;\n",
    );
    assert_eq!(out, "42");
}

// Tests that list unpacking can target static properties with index access and append:
// `class Bag { public static array $items = [0]; }`
// `[Bag::$items[0], Bag::$items[]] = [7, 8];` outputs "7 8".
/// Verifies that list unpack static property targets.
#[test]
fn test_list_unpack_static_property_targets() {
    let out = compile_and_run(
        "<?php\nclass Bag { public static array $items = [0]; }\n[Bag::$items[0], Bag::$items[]] = [7, 8];\necho Bag::$items[0] . \" \" . Bag::$items[1];\n",
    );
    assert_eq!(out, "7 8");
}

// Tests that list unpacking from a shorter array yields null for missing keys
// so `??` treats them as null: `[$a, $b, $c] = [10]; echo ($a ?? 'n') ... ;`
// outputs "10:n:n". Regression for #337.
/// Verifies that list unpack missing keys null.
#[test]
fn test_list_unpack_missing_keys_null() {
    let out = compile_and_run(
        "<?php\n[$a, $b, $c] = [10];\necho ($a ?? 'n') . ':' . ($b ?? 'n') . ':' . ($c ?? 'n');\n",
    );
    assert_eq!(out, "10:n:n");
}

// Tests that list unpacking more targets than elements still reads the present
// elements: `[$a, $b] = [1, 2, 3];` outputs "1:2". Regression for #337.
/// Verifies that list unpack partial read.
#[test]
fn test_list_unpack_partial_read() {
    let out = compile_and_run("<?php\n[$a, $b] = [1, 2, 3];\necho $a . ':' . $b;\n");
    assert_eq!(out, "1:2");
}

// Tests that list unpacking from an empty array yields null for every target:
// `[$a, $b] = []; echo ($a ?? 'n') ... ;` outputs "n:n". Regression for #337.
/// Verifies that list unpack empty array null.
#[test]
fn test_list_unpack_empty_array_null() {
    let out = compile_and_run("<?php\n[$a, $b] = [];\necho ($a ?? 'n') . ':' . ($b ?? 'n');\n");
    assert_eq!(out, "n:n");
}

// --- call_user_func_array ---

// Tests basic `call_user_func_array("add", [3, 4])` where `add($a, $b) { return $a + $b; }`
// outputs "7".
/// Verifies that call user func array basic.
#[test]
fn test_call_user_func_array_basic() {
    let out = compile_and_run("<?php\nfunction add($a, $b) { return $a + $b; }\necho call_user_func_array(\"add\", [3, 4]);\n");
    assert_eq!(out, "7");
}

/// Verifies a callable boxed behind `mixed` remains recognizable by `is_callable()`.
#[test]
fn test_is_callable_accepts_boxed_callable_descriptor() {
    let out = compile_and_run(
        r#"<?php
function accepts_mixed(mixed $value): bool {
    return is_callable($value);
}
echo accepts_mixed(function () { return 1; }) ? "yes" : "no";
"#,
    );
    assert_eq!(out, "yes");
}

// Tests `call_user_func_array("double", [21])` where `double($n) { return $n * 2; }`
// outputs "42".
/// Verifies that call user func array single arg.
#[test]
fn test_call_user_func_array_single_arg() {
    let out = compile_and_run("<?php\nfunction double($n) { return $n * 2; }\necho call_user_func_array(\"double\", [21]);\n");
    assert_eq!(out, "42");
}

// Tests that `call_user_func_array("greet", ["World"])` returns a string:
// `function greet($name) { return "Hello " . $name; }` outputs "Hello World".
/// Verifies that call user func array string return.
#[test]
fn test_call_user_func_array_string_return() {
    let out = compile_and_run("<?php\nfunction greet($name) { return \"Hello \" . $name; }\necho call_user_func_array(\"greet\", [\"World\"]);\n");
    assert_eq!(out, "Hello World");
}

// Tests that `call_user_func_array` can invoke a builtin function by its string name:
// `call_user_func_array("STRLEN", ["hello"])` outputs "5".
/// Verifies that call user func array string builtin callback.
#[test]
fn test_call_user_func_array_string_builtin_callback() {
    let out = compile_and_run(r#"<?php echo call_user_func_array("STRLEN", ["hello"]);"#);
    assert_eq!(out, "5");
}

// Tests `call_user_func_array(summarize(...), [7, 8, 9])` with a variadic callback:
// `summarize($head = 1, ...$rest)` outputs "7:2" (head=7, rest has 2 elements).
/// Verifies that call user func by ref callable parameter uses descriptor entry.
#[test]
fn test_call_user_func_by_ref_callable_parameter_uses_descriptor_entry() {
    let out = compile_and_run(
        r#"<?php
function run(callable &$cb): void {
    echo call_user_func($cb, 6);
}
$cb = function($n) { return $n * 2; };
run($cb);
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies `call_user_func()` reads by-value captures from the callable descriptor snapshot.
#[test]
fn test_call_user_func_captured_closure_descriptor_uses_invoker_snapshot() {
    let source = r#"<?php
$prefix = "old";
$cb = function(string $name) use ($prefix): string {
    return $prefix . $name;
};
$prefix = "new";
echo call_user_func($cb, "Ada");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "oldAda");

    let dir = make_cli_test_dir("elephc_call_user_func_capture_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "call_user_func closure descriptors should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies `call_user_func()` can invoke callable descriptors loaded from arrays.
#[test]
fn test_call_user_func_array_element_descriptor_uses_invoker_snapshot() {
    let source = r#"<?php
$prefix = "old";
$callbacks = [function(string $name) use ($prefix): string {
    return $prefix . $name;
}];
$prefix = "new";
echo call_user_func($callbacks[0], "Ada");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "oldAda");

    let dir = make_cli_test_dir("elephc_call_user_func_array_element_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "call_user_func array element descriptors should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies descriptor invokers pass runtime by-reference arguments by value for callable params.
#[test]
fn test_call_user_func_callable_param_descriptor_passes_by_value() {
    let source = r#"<?php
function run(callable $cb): void {
    $value = 4;
    call_user_func($cb, $value);
    echo $value;
}
$cb = function(int &$n): void {
    $n = $n + 3;
};
run($cb);
"#;
    let output = compile_and_run_capture(source);
    assert_eq!(output.stdout, "4");
    assert!(
        output.stderr.contains("must be passed by reference, value given"),
        "stderr: {:?}",
        output.stderr
    );

    let dir = make_cli_test_dir("elephc_call_user_func_descriptor_invoker_by_ref_arg");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("cufa_invoker_ref_cell"),
        "descriptor invoker should receive variable args as ref-cell markers:\n{}",
        user_asm
    );
    assert!(
        user_asm.contains("cufa_descriptor_invoker_ready"),
        "call_user_func callable params should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies descriptor invokers dereference variable markers for by-value parameters.
#[test]
fn test_call_user_func_callable_param_descriptor_derefs_by_value_argument() {
    let out = compile_and_run(
        r#"<?php
function run(callable $cb): void {
    $value = 4;
    echo call_user_func($cb, $value);
    echo ":";
    echo $value;
}
$cb = function(int $n): int {
    return $n + 1;
};
run($cb);
"#,
    );
    assert_eq!(out, "5:4");
}

/// Verifies that call user func dynamic string user callback.
#[test]
fn test_call_user_func_dynamic_string_user_callback() {
    let out = compile_and_run(
        r#"<?php
function add_pair($left, $right): int {
    return $left + $right;
}
$callback = "ADD_PAIR";
echo call_user_func($callback, 2, 5);
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies that call user func dynamic string boxes string return.
#[test]
fn test_call_user_func_dynamic_string_boxes_string_return() {
    let out = compile_and_run(
        r#"<?php
function greet_dynamic(string $name): string {
    return "hi " . $name;
}
$callback = "greet_dynamic";
echo call_user_func($callback, "Ada");
"#,
    );
    assert_eq!(out, "hi Ada");
}

/// Verifies that call user func dynamic string builtin callback.
#[test]
fn test_call_user_func_dynamic_string_builtin_callback() {
    let out = compile_and_run(
        r#"<?php
$callback = "STRLEN";
echo call_user_func($callback, "hello");
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies that call user func dynamic string static method callback.
#[test]
fn test_call_user_func_dynamic_string_static_method_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public static function wrap(string $value): string {
        return "[" . $value . "]";
    }
}

$callback = "Formatter::wrap";
echo call_user_func($callback, "ok");
"#,
    );
    assert_eq!(out, "[ok]");
}

/// Verifies that descriptor invokers do not rewrite the caller's indexed arg array.
#[test]
fn test_call_user_func_array_dynamic_string_keeps_indexed_args_usable_after_invocation() {
    let out = compile_and_run(
        r#"<?php
function greet_again(string $name): string {
    return "hi " . $name;
}
$callback = "greet_again";
$args = ["Ada"];
echo call_user_func_array($callback, $args);
echo ":";
echo $args[0];
"#,
    );
    assert_eq!(out, "hi Ada:Ada");
}

/// Verifies that call user func array dynamic string assoc callback.
#[test]
fn test_call_user_func_array_dynamic_string_assoc_callback() {
    let out = compile_and_run(
        r#"<?php
function stamp_named(string $prefix, int $value): string {
    return $prefix . ":" . $value;
}
$callback = "stamp_named";
$args = ["value" => 7, "prefix" => "id"];
echo call_user_func_array($callback, $args);
"#,
    );
    assert_eq!(out, "id:7");
}

/// Verifies that descriptor invokers do not rewrite the caller's associative arg array.
#[test]
fn test_call_user_func_array_dynamic_string_keeps_assoc_args_usable_after_invocation() {
    let out = compile_and_run(
        r#"<?php
function stamp_again(string $prefix, int $value): string {
    return $prefix . ":" . $value;
}
$callback = "stamp_again";
$args = ["value" => 7, "prefix" => "id"];
echo call_user_func_array($callback, $args);
echo ":";
echo $args["prefix"];
echo ":";
echo $args["value"];
"#,
    );
    assert_eq!(out, "id:7:id:7");
}

/// Verifies that call user func array dynamic string builtin assoc callback.
#[test]
fn test_call_user_func_array_dynamic_string_builtin_assoc_callback() {
    let out = compile_and_run(
        r#"<?php
$callback = "strlen";
$args = ["string" => "hello"];
echo call_user_func_array($callback, $args);
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies that call user func array dynamic string static method assoc callback.
#[test]
fn test_call_user_func_array_dynamic_string_static_method_assoc_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public static function join(string $prefix, int $value): string {
        return $prefix . ":" . $value;
    }
}

$callback = "Formatter::join";
$args = ["value" => 7, "prefix" => "id"];
echo call_user_func_array($callback, $args);
"#,
    );
    assert_eq!(out, "id:7");
}

/// Verifies that call user func invokable object callback.
#[test]
fn test_call_user_func_invokable_object_callback() {
    let out = compile_and_run(
        r#"<?php
class Twice {
    public function __invoke(int $value): int {
        return $value * 2;
    }
}

echo call_user_func(new Twice(), 9);
"#,
    );
    assert_eq!(out, "18");
}

/// Verifies that call user func array instance method array callback.
#[test]
fn test_call_user_func_array_instance_method_array_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public function join(string $prefix, int $value): string {
        return $prefix . ":" . $value;
    }
}

$formatter = new Formatter();
$args = ["value" => 7, "prefix" => "id"];
echo call_user_func_array([$formatter, "join"], $args);
"#,
    );
    assert_eq!(out, "id:7");
}

/// Verifies that call user func static method array callback.
#[test]
fn test_call_user_func_static_method_array_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public static function wrap(string $value): string {
        return "[" . $value . "]";
    }
}

echo call_user_func(["Formatter", "wrap"], "ok");
"#,
    );
    assert_eq!(out, "[ok]");
}

/// Verifies that call user func variable instance method array callback.
#[test]
fn test_call_user_func_variable_instance_method_array_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public function join(string $prefix, int $value): string {
        return $prefix . ":" . $value;
    }
}

$formatter = new Formatter();
$callback = [$formatter, "join"];
echo call_user_func($callback, "id", 7);
"#,
    );
    assert_eq!(out, "id:7");
}

/// Verifies that call user func array variable static method array callback.
#[test]
fn test_call_user_func_array_variable_static_method_array_callback() {
    let out = compile_and_run(
        r#"<?php
class Formatter {
    public static function wrap(string $value): string {
        return "[" . $value . "]";
    }
}

$callback = [Formatter::class, "wrap"];
$args = ["value" => "ok"];
echo call_user_func_array($callback, $args);
"#,
    );
    assert_eq!(out, "[ok]");
}

/// Verifies static method callable arrays route through descriptor invokers.
#[test]
fn test_call_user_func_array_static_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public static function wrap(string $value = "ok", ...$rest): string {
        return "[" . $value . ":" . count($rest) . "]";
    }
}

$callback = [Formatter::class, "wrap"];
$args = [];
echo call_user_func_array($callback, $args);
echo "|";
$args = ["id", 9];
echo call_user_func_array($callback, $args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "[ok:0]|[id:1]");

    let dir = make_cli_test_dir("elephc_static_array_callable_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_static_method") && user_asm.contains("callable_invoker"),
        "static method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies `call_user_func()` static method callable arrays use descriptor invokers.
#[test]
fn test_call_user_func_static_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public static function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

$callback = [Formatter::class, "join"];
echo call_user_func($callback, "a");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b");

    let dir = make_cli_test_dir("elephc_static_array_callable_call_user_func_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_static_method") && user_asm.contains("callable_invoker"),
        "call_user_func static method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies runtime-selected static method callable arrays use descriptor invokers.
#[test]
fn test_call_user_func_array_runtime_static_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class RuntimeStaticFormatter {
    public static function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

function choose_runtime_string(string $value): string {
    return $value;
}

$class = choose_runtime_string(RuntimeStaticFormatter::class);
$method = choose_runtime_string("JOIN");
$callback = [$class, $method];
$args = [0 => "a", "right" => "r"];
echo call_user_func_array($callback, $args);
echo "|" . count($args) . ":" . $args[0] . ":" . $args["right"];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:r|2:a:r");

    let dir = make_cli_test_dir("elephc_runtime_static_array_callable_cufa_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_array_runtime_done") && user_asm.contains("callable_invoker"),
        "runtime-selected static method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies inline runtime-selected static method callable arrays use descriptor invokers.
#[test]
fn test_call_user_func_literal_runtime_static_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class RuntimeLiteralStaticFormatter {
    public static function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

function choose_runtime_literal_string(string $value): string {
    return $value;
}

$class = choose_runtime_literal_string(RuntimeLiteralStaticFormatter::class);
$method = choose_runtime_literal_string("JOIN");
echo call_user_func([$class, $method], "a");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b");

    let dir = make_cli_test_dir("elephc_literal_runtime_static_array_callable_cuf_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_array_runtime_done") && user_asm.contains("callable_invoker"),
        "inline runtime-selected static method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// `call_user_func()` passes every argument by value, so a positional+spread call to a static
/// method with a by-reference parameter warns and leaves the caller's variable alone. `php -n`
/// prints (stdout) `\nWarning: Bumper::bump(): Argument #1 ($value) must be passed by reference,
/// value given in %s on line 11\n5`.
#[test]
fn test_call_user_func_static_method_array_positional_spread_preserves_by_ref_arg() {
    let source = r#"<?php
class Bumper {
    public static function bump(int &$value, int $extra): void {
        $value = $value + 5 + $extra;
    }
}

$callback = [Bumper::class, "bump"];
$value = 5;
$args = [3];
call_user_func($callback, $value, ...$args);
echo $value;
"#;
    let out = compile_and_run_capture(source);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "5");
    assert!(
        out.stderr.contains("Warning: Bumper::bump(): Argument #1 ($value) must be passed by reference, value given"),
        "missing by-ref warning: {}",
        out.stderr
    );

    let dir = make_cli_test_dir("elephc_static_array_callable_positional_spread_ref_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_static_method") && user_asm.contains("callable_invoker"),
        "static method array callbacks with positional+spread by-ref args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies `call_user_func()` invokable objects use descriptor invokers.
#[test]
fn test_call_user_func_invokable_object_uses_descriptor_invoker() {
    let source = r#"<?php
class Twice {
    public function __invoke(int $value): int {
        return $value * 2;
    }
}

echo call_user_func(new Twice(), 9);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "18");

    let dir = make_cli_test_dir("elephc_invokable_object_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "invokable object callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies `call_user_func()` invokable object spread args still use descriptor invokers.
#[test]
fn test_call_user_func_invokable_object_spread_uses_descriptor_invoker() {
    let source = r#"<?php
class Wrap {
    public function __invoke(string $value, string $suffix = "!"): string {
        return "<" . $value . $suffix . ">";
    }
}

$args = ["Ada"];
echo call_user_func(new Wrap(), ...$args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<Ada!>");

    let dir = make_cli_test_dir("elephc_invokable_object_spread_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "invokable object callbacks with spread args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies invokable object positional+spread args stay on descriptor invokers.
#[test]
fn test_call_user_func_invokable_object_positional_spread_uses_descriptor_invoker() {
    let source = r#"<?php
class Wrap {
    public function __invoke(string $left, string $middle, string $right): string {
        return "<" . $left . ":" . $middle . ":" . $right . ">";
    }
}

$first = ["Ada"];
$second = ["!"];
echo call_user_func(new Wrap(), "hi", ...$first, ...$second);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<hi:Ada:!>");

    let dir = make_cli_test_dir("elephc_invokable_object_positional_spread_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "invokable object callbacks with positional+spread args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies instance-method callable arrays use descriptor invokers for direct calls.
#[test]
fn test_call_user_func_instance_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

$formatter = new Formatter();
echo call_user_func([$formatter, "join"], "a");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b");

    let dir = make_cli_test_dir("elephc_instance_array_callable_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies runtime-selected instance method callable arrays use descriptor invokers.
#[test]
fn test_call_user_func_runtime_instance_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class RuntimeInstanceFormatter {
    public function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

function choose_runtime_method(string $name): string {
    return $name;
}

$formatter = new RuntimeInstanceFormatter();
$method = choose_runtime_method("JOIN");
$callback = [$formatter, $method];
echo call_user_func($callback, "a");
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b");

    let dir = make_cli_test_dir("elephc_runtime_instance_array_callable_cuf_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_array_runtime_done") && user_asm.contains("callable_invoker"),
        "runtime-selected instance method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies inline runtime-selected instance method callable arrays use descriptor invokers.
#[test]
fn test_call_user_func_array_literal_runtime_instance_method_array_uses_descriptor_invoker() {
    let source = r#"<?php
class RuntimeLiteralInstanceFormatter {
    public function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

function choose_runtime_literal_method(string $name): string {
    return $name;
}

$formatter = new RuntimeLiteralInstanceFormatter();
$method = choose_runtime_literal_method("JOIN");
echo call_user_func_array([$formatter, $method], ["left" => "a", "right" => "r"]);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:r");

    let dir = make_cli_test_dir("elephc_literal_runtime_instance_array_callable_cufa_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_array_runtime_done") && user_asm.contains("callable_invoker"),
        "inline runtime-selected instance method array callbacks should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies instance-method callable arrays keep spread args on the descriptor invoker path.
#[test]
fn test_call_user_func_instance_method_array_spread_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

$formatter = new Formatter();
$args = ["a"];
echo call_user_func([$formatter, "join"], ...$args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b");

    let dir = make_cli_test_dir("elephc_instance_array_callable_spread_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks with spread args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies instance-method callable arrays keep positional+spread args on descriptor invokers.
#[test]
fn test_call_user_func_instance_method_array_positional_spread_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public function join(string $left, string $middle, string $right = "c"): string {
        return $left . ":" . $middle . ":" . $right;
    }
}

$formatter = new Formatter();
$args = ["b"];
echo call_user_func([$formatter, "join"], "a", ...$args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b:c");

    let dir = make_cli_test_dir("elephc_instance_array_callable_positional_spread_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks with positional+spread args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// `call_user_func()` passes every argument by value, so a positional+spread call to an instance
/// method with a by-reference parameter warns and leaves the caller's variable alone. `php -n`
/// prints (stdout) `\nWarning: Bumper::bump(): Argument #1 ($value) must be passed by reference,
/// value given in %s on line 20\n5`.
#[test]
fn test_call_user_func_instance_method_array_positional_spread_preserves_by_ref_arg() {
    let source = r#"<?php
class Bumper {
    public int $step = 0;

    public function __construct(int $step) {
        $this->step = $step;
    }

    public function bump(int &$value, int $extra): void {
        $value = $value + $this->step + $extra;
    }
}

$bumper = new Bumper(7);
$value = 5;
$args = [2];
call_user_func([$bumper, "bump"], $value, ...$args);
echo $value;
"#;
    let out = compile_and_run_capture(source);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "5");
    assert!(
        out.stderr.contains("Warning: Bumper::bump(): Argument #1 ($value) must be passed by reference, value given"),
        "missing by-ref warning: {}",
        out.stderr
    );

    let dir = make_cli_test_dir("elephc_instance_array_callable_positional_spread_ref_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks with positional+spread by-ref args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies instance-method callable arrays use descriptor invokers for literal named args.
#[test]
fn test_call_user_func_array_instance_method_literal_assoc_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public function join(string $prefix, int $value): string {
        return $prefix . ":" . $value;
    }
}

$formatter = new Formatter();
echo call_user_func_array([$formatter, "join"], ["value" => 7, "prefix" => "id"]);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "id:7");

    let dir = make_cli_test_dir("elephc_instance_array_callable_assoc_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks with literal named args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies instance-method callable arrays use descriptor invokers for dynamic indexed args.
#[test]
fn test_call_user_func_array_instance_method_dynamic_indexed_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

$formatter = new Formatter();
$args = ["a"];
echo call_user_func_array([$formatter, "join"], $args);
echo "|" . count($args) . ":" . $args[0];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b|1:a");

    let dir = make_cli_test_dir("elephc_instance_array_callable_dynamic_indexed_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks with dynamic indexed args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies invokable objects use descriptor invokers for dynamic indexed argument arrays.
#[test]
fn test_call_user_func_array_invokable_object_dynamic_indexed_uses_descriptor_invoker() {
    let source = r#"<?php
class Wrap {
    public function __invoke(string $value): string {
        return "<" . $value . ">";
    }
}

$callback = new Wrap();
$args = ["dyn"];
echo call_user_func_array($callback, $args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<dyn>");

    let dir = make_cli_test_dir("elephc_invokable_object_dynamic_indexed_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "invokable object callbacks with dynamic indexed args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies receiver-bound callable arrays use descriptor invokers for dynamic associative args.
#[test]
fn test_call_user_func_array_instance_method_dynamic_assoc_uses_descriptor_invoker() {
    let source = r#"<?php
class Formatter {
    public function join(string $left, string $right = "b"): string {
        return $left . ":" . $right;
    }
}

$formatter = new Formatter();
$args = [0 => "a", "right" => "r"];
echo call_user_func_array([$formatter, "join"], $args);
echo "|" . count($args) . ":" . $args[0] . ":" . $args["right"];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:r|2:a:r");

    let dir = make_cli_test_dir("elephc_instance_array_callable_dynamic_assoc_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "instance method array callbacks with dynamic assoc args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies invokable objects use descriptor invokers for dynamic associative argument hashes.
#[test]
fn test_call_user_func_array_invokable_object_dynamic_assoc_uses_descriptor_invoker() {
    let source = r#"<?php
class Wrap {
    public function __invoke(string $value = "fallback", string $suffix = "!"): string {
        return "<" . $value . $suffix . ">";
    }
}

$callback = new Wrap();
$args = ["suffix" => "?"];
echo call_user_func_array($callback, $args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<fallback?>");

    let dir = make_cli_test_dir("elephc_invokable_object_dynamic_assoc_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_instance_method") && user_asm.contains("callable_invoker"),
        "invokable object callbacks with dynamic assoc args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies receiver-bound callable arrays use descriptor invokers for opaque mixed args.
#[test]
fn test_call_user_func_array_instance_method_runtime_opaque_args_use_descriptor_invoker() {
    let source = r#"<?php
function choose_args(bool $assoc): mixed {
    if ($assoc) {
        return ["right" => "r"];
    }
    return ["a", "b"];
}

class Formatter {
    public function join(string $left = "x", string $right = "y"): string {
        return $left . ":" . $right;
    }
}

$formatter = new Formatter();
echo call_user_func_array([$formatter, "join"], choose_args(false));
echo "|";
echo call_user_func_array([$formatter, "join"], choose_args(true));
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "a:b|x:r");

    let dir = make_cli_test_dir("elephc_instance_array_callable_runtime_opaque_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("receiver_mixed_indexed_args")
            && user_asm.contains("receiver_mixed_assoc_args")
            && user_asm.contains("callable_invoker"),
        "instance method array callbacks with runtime-opaque args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies invokable objects use descriptor invokers for opaque mixed argument containers.
#[test]
fn test_call_user_func_array_invokable_object_runtime_opaque_args_use_descriptor_invoker() {
    let source = r#"<?php
function opaque(mixed $value): mixed {
    return $value;
}

class Wrap {
    public function __invoke(string $value = "fallback", string $suffix = "!"): string {
        return "<" . $value . $suffix . ">";
    }
}

$callback = new Wrap();
$items = ["value"];
$assoc = ["suffix" => "?"];
echo call_user_func_array($callback, opaque($items));
echo "|" . count($items) . ":" . $items[0];
echo "|";
echo call_user_func_array($callback, opaque($assoc));
echo "|" . count($assoc) . ":" . $assoc["suffix"];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "<value!>|1:value|<fallback?>|1:?");

    let dir = make_cli_test_dir("elephc_invokable_object_runtime_opaque_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("receiver_mixed_indexed_args")
            && user_asm.contains("receiver_mixed_assoc_args")
            && user_asm.contains("callable_invoker"),
        "invokable object callbacks with runtime-opaque args should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies that call user func array dynamic args for callable without known signature.
#[test]
fn test_call_user_func_array_dynamic_args_for_callable_without_known_signature() {
    let out = compile_and_run(
        r#"<?php
function make_callback(): callable {
    return function(string $prefix): int {
        echo $prefix;
        return 7;
    };
}
$args = ["abc"];
echo call_user_func_array(make_callback(), $args);
"#,
    );
    assert_eq!(out, "abc7");
}

/// Verifies that call user func array unknown signature dynamic args overflow stack.
#[test]
fn test_call_user_func_array_unknown_signature_dynamic_args_overflow_stack() {
    let out = compile_and_run(
        r#"<?php
function make_callback(): callable {
    return function(
        $a1, $a2, $a3, $a4, $a5,
        $a6, $a7, $a8, $a9, $a10,
        $a11, $a12, $a13, $a14, $a15,
        $a16, $a17, $a18, $a19, $a20
    ): int {
        return $a1 + $a2 + $a3 + $a4 + $a5
            + $a6 + $a7 + $a8 + $a9 + $a10
            + $a11 + $a12 + $a13 + $a14 + $a15
            + $a16 + $a17 + $a18 + $a19 + $a20;
    };
}

$args = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
         11, 12, 13, 14, 15, 16, 17, 18, 19, 20];
echo call_user_func_array(make_callback(), $args);
"#,
    );
    assert_eq!(out, "210");
}

/// Verifies that call user func array unknown signature captured callback dynamic args overflow stack.
#[test]
fn test_call_user_func_array_unknown_signature_captured_callback_dynamic_args_overflow_stack() {
    let dir = make_cli_test_dir("elephc_cufa_unknown_stacked_capture_descriptor_invoker");
    let (user_asm, runtime_asm, required_libraries) = compile_source_to_asm_with_options(
        r#"<?php
$base = 10;
$callbacks = [
    function(
        $a1, $a2, $a3, $a4, $a5,
        $a6, $a7, $a8, $a9, $a10,
        $a11, $a12, $a13, $a14, $a15,
        $a16, $a17, $a18, $a19, $a20
    ) use ($base): int {
        return $base + $a1 + $a2 + $a3 + $a4 + $a5
            + $a6 + $a7 + $a8 + $a9 + $a10
            + $a11 + $a12 + $a13 + $a14 + $a15
            + $a16 + $a17 + $a18 + $a19 + $a20;
    }
];
$cb = $callbacks[0];
$args = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
         11, 12, 13, 14, 15, 16, 17, 18, 19, 20];
echo call_user_func_array($cb, $args);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );
    assert!(
        user_asm.contains("cufa_descriptor_invoker_ready"),
        "stacked closure captures should route through the descriptor invoker:\n{}",
        user_asm
    );
    let out = assemble_and_run(
        &user_asm,
        &runtime_obj_for_asm(&runtime_asm),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    assert_eq!(out, "220");

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies that call user func array unknown signature dynamic string args overflow stack.
#[test]
fn test_call_user_func_array_unknown_signature_dynamic_string_args_overflow_stack() {
    let out = compile_and_run(
        r#"<?php
function make_callback(): callable {
    return function(string $a, string $b, string $c, string $d, string $e, string $f): int {
        echo $a . $b . $c . $d . $e . $f;
        return 1;
    };
}

$args = ["a", "b", "c", "d", "e", "f"];
echo call_user_func_array(make_callback(), $args);
"#,
    );
    assert_eq!(out, "abcdef1");
}

/// Verifies that call user func array dynamic assoc args for known signature.
#[test]
fn test_call_user_func_array_dynamic_assoc_args_for_known_signature() {
    let out = compile_and_run(
        r#"<?php
function stamp($prefix, $value): int {
    echo $prefix;
    echo ":";
    echo $value;
    return 9;
}
$args = ["value" => 7, "prefix" => "id"];
echo call_user_func_array("stamp", $args);
"#,
    );
    assert_eq!(out, "id:79");
}

/// Verifies that call user func array variadic callback.
#[test]
fn test_call_user_func_array_variadic_callback() {
    let out = compile_and_run(
        "<?php
        function summarize($head = 1, ...$rest) {
            echo $head;
            echo \":\";
            echo count($rest);
        }
        call_user_func_array(summarize(...), [7, 8, 9]);
        ",
    );
    assert_eq!(out, "7:2");
}

// Tests that `call_user_func_array(count_parts(...), [1.5, 2.5])` correctly counts
// a variadic parameter containing float values: outputs "2".
/// Verifies that call user func array dynamic assoc args for variadic callback.
#[test]
fn test_call_user_func_array_dynamic_assoc_args_for_variadic_callback() {
    let out = compile_and_run(
        r#"<?php
function summarize($head, ...$rest) {
    echo $head;
    echo ":";
    foreach ($rest as $key => $value) {
        echo $key . "=" . $value . ";";
    }
}
$args = ["head" => 1, "x" => 2, "y" => 3];
call_user_func_array("summarize", $args);
"#,
    );
    assert_eq!(out, "1:x=2;y=3;");
}

/// Verifies that runtime string callback dispatch preserves descriptor default and variadic metadata.
#[test]
fn test_call_user_func_array_dynamic_string_uses_descriptor_default_and_variadic_metadata() {
    let out = compile_and_run(
        r#"<?php
function collect($head = 5, ...$rest) {
    echo $head . ":" . count($rest);
}
$callback = "COLLECT";
$args = [];
call_user_func_array($callback, $args);
"#,
    );
    assert_eq!(out, "5:0");
}

/// Verifies that one descriptor invoker accepts both indexed and associative argument containers.
#[test]
fn test_call_user_func_array_dynamic_string_descriptor_invoker_branches_on_mixed_arg_shape() {
    let source = r#"<?php
function render(string $prefix = "hi", string $name = "Ada", ...$rest): string {
    return $prefix . " " . $name . ":" . count($rest);
}
$callback = "render";
$indexed = ["yo", "Bob", "tail"];
$assoc = ["name" => "Ada", "extra" => "x"];
echo call_user_func_array($callback, $indexed);
echo "|";
echo call_user_func_array($callback, $assoc);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "yo Bob:1|hi Ada:1");

    let dir = make_cli_test_dir("elephc_descriptor_invoker_mixed_arg_shapes");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("cufa_mixed_indexed") && user_asm.contains("cufa_mixed_assoc"),
        "descriptor invoker should branch on boxed argument container tags:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies dynamic string descriptor invokers normalize runtime-opaque mixed argument containers.
#[test]
fn test_call_user_func_array_dynamic_string_runtime_opaque_args_uses_descriptor_invoker() {
    let source = r#"<?php
function passthrough(mixed $value): mixed {
    return $value;
}

function render(string $prefix = "hi", string $name = "Ada", ...$rest): string {
    return $prefix . " " . $name . ":" . count($rest);
}

$callback = "render";
echo call_user_func_array($callback, passthrough(["yo", "Bob", "tail"]));
echo "|";
echo call_user_func_array($callback, passthrough(["name" => "Ada", "extra" => "x"]));
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "yo Bob:1|hi Ada:1");

    let dir = make_cli_test_dir("elephc_dynamic_string_runtime_opaque_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("cufa_normalize_mixed_indexed")
            && user_asm.contains("cufa_normalize_mixed_assoc")
            && user_asm.contains("callable_invoker"),
        "dynamic string callbacks with runtime-opaque args should normalize through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies branch-selected captured callables route through `call_user_func_array()` descriptor invokers.
#[test]
fn test_call_user_func_array_complex_captured_callable_expr_uses_descriptor_invoker() {
    let source = r#"<?php
class Counter {
    public int $base = 0;

    public function add(int $n = 4): int {
        return $n + $this->base;
    }
}

$left = new Counter();
$left->base = 3;
$right = new Counter();
$right->base = 7;
$use_left = false;
echo call_user_func_array($use_left ? $left->add(...) : $right->add(...), [5]);
echo ",";
echo call_user_func_array($use_left ? $left->add(...) : $right->add(...), []);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "12,11");

    let dir = make_cli_test_dir("elephc_call_user_func_array_complex_callable_expr_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "call_user_func_array branch-selected captured callable calls should route through descriptor invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies descriptor invokers pass by-reference literal args by value for branch callbacks.
#[test]
fn test_call_user_func_array_complex_captured_callable_expr_passes_by_value() {
    let source = r#"<?php
class Counter {
    public int $step = 0;

    public function bump(int &$n): void {
        $n = $n + $this->step;
    }
}

$left = new Counter();
$left->step = 3;
$right = new Counter();
$right->step = 7;
$use_left = false;
$value = 5;
call_user_func_array($use_left ? $left->bump(...) : $right->bump(...), [$value]);
echo $value;
"#;
    let output = compile_and_run_capture(source);
    assert_eq!(output.stdout, "5");
    assert!(
        output
            .stderr
            .contains("Counter::bump(): Argument #1 ($n) must be passed by reference, value given"),
        "stderr: {:?}",
        output.stderr
    );
}

/// Verifies returned method FCC descriptors use their runtime receiver in `call_user_func_array()`.
#[test]
fn test_call_user_func_array_returned_method_fcc_uses_descriptor_receiver() {
    let source = r#"<?php
class ReturnedFccArrayPrefixer {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }
}

function make_returned_fcc_array_callback(): callable {
    $first = new ReturnedFccArrayPrefixer();
    $first->prefix = "first:";
    $second = new ReturnedFccArrayPrefixer();
    $second->prefix = "second:";
    $callback = $first->wrap(...);
    $first = $second;
    return $callback;
}

echo call_user_func_array(make_returned_fcc_array_callback(), ["Ada"]);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "first:Ada");

    let dir = make_cli_test_dir("elephc_call_user_func_array_returned_fcc_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "returned callable descriptors should route through call_user_func_array() invokers:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies callback runtimes preserve descriptor receivers from returned method FCC expressions.
#[test]
fn test_array_map_returned_method_fcc_expr_uses_descriptor_receiver() {
    let source = r#"<?php
class ReturnedMapExprPrefixer {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }
}

function make_returned_map_expr_callback(): callable {
    $first = new ReturnedMapExprPrefixer();
    $first->prefix = "first:";
    $second = new ReturnedMapExprPrefixer();
    $second->prefix = "second:";
    $callback = $first->wrap(...);
    $first = $second;
    return $callback;
}

$out = array_map(make_returned_map_expr_callback(), ["Ada"]);
echo $out[0];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "first:Ada");

    let dir = make_cli_test_dir("elephc_array_map_returned_fcc_expr_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("descriptor_callback_wrapper") && user_asm.contains("callable_invoker"),
        "array_map returned callable expressions should route through descriptor callback envs:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies callback runtimes preserve descriptor receivers from runtime callable variables.
#[test]
fn test_array_map_returned_method_fcc_variable_uses_descriptor_receiver() {
    let source = r#"<?php
class ReturnedMapVarPrefixer {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }
}

function make_returned_map_var_callback(): callable {
    $first = new ReturnedMapVarPrefixer();
    $first->prefix = "first:";
    $second = new ReturnedMapVarPrefixer();
    $second->prefix = "second:";
    $callback = $first->wrap(...);
    $first = $second;
    return $callback;
}

$callback = make_returned_map_var_callback();
$out = array_map($callback, ["Ada"]);
echo $out[0];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "first:Ada");

    let dir = make_cli_test_dir("elephc_array_map_returned_fcc_variable_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("descriptor_callback_wrapper") && user_asm.contains("callable_invoker"),
        "array_map runtime callable variables should route through descriptor callback envs:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies callable returns inspect runtime array slots when flow inference retained an older
/// indexed element type from a prior assignment.
#[test]
fn test_callable_return_normalizes_stale_indexed_array_element_type() {
    let source = r#"<?php
class StaleArrayCallableTarget {
    public static function run(): string {
        return "ok";
    }
}

function make_stale_array_callable(): callable {
    $callback = [1, 2];
    $callback = [StaleArrayCallableTarget::class, "run"];
    return $callback;
}

echo (make_stale_array_callable())();
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "ok");
}

/// Verifies callable-array variables use descriptor callback environments in array_map.
#[test]
fn test_array_map_callable_array_variable_uses_descriptor_receiver() {
    let source = r#"<?php
class CallableArrayMapPrefixer {
    public string $prefix = "";

    public function wrap(string $name): string {
        return $this->prefix . $name;
    }
}

$first = new CallableArrayMapPrefixer();
$first->prefix = "first:";
$second = new CallableArrayMapPrefixer();
$second->prefix = "second:";
$callback = [$first, "wrap"];
$first = $second;
$out = array_map($callback, ["Ada"]);
echo $out[0];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "first:Ada");

    let dir = make_cli_test_dir("elephc_array_map_callable_array_descriptor");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("descriptor_callback_wrapper") && user_asm.contains("callable_invoker"),
        "array_map callable-array variables should route through descriptor callback envs:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies that capture-free closure descriptors expose the uniform array invoker.
#[test]
fn test_call_user_func_array_closure_descriptor_uses_invoker() {
    let source = r#"<?php
$callbacks = [function(string $name, string $prefix = "hi"): string {
    return $prefix . " " . $name;
}];
$args = ["name" => "Ada", "prefix" => "yo"];
echo call_user_func_array($callbacks[0], $args);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "yo Ada");

    let dir = make_cli_test_dir("elephc_closure_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "capture-free closure dispatch should emit a descriptor invoker:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies captured closure descriptors expose invokers with runtime capture slots.
#[test]
fn test_call_user_func_array_captured_closure_descriptor_uses_invoker() {
    let source = r#"<?php
$prefix = "old";
$callbacks = [function(string $name) use ($prefix): string {
    return $prefix . $name;
}];
$prefix = "new";
echo call_user_func_array($callbacks[0], ["name" => "Ada"]);
echo "|";
echo call_user_func_array($callbacks[0], ["Bob"]);
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "oldAda|oldBob");

    let dir = make_cli_test_dir("elephc_captured_closure_descriptor_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("callable_invoker"),
        "captured closure dispatch should emit a descriptor invoker:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies by-reference captures survive descriptor invoker dispatch.
#[test]
fn test_call_user_func_array_captured_closure_descriptor_preserves_by_ref_capture() {
    let out = compile_and_run(
        r#"<?php
$value = 1;
$callbacks = [function() use (&$value): void {
    $value = $value + 2;
}];
call_user_func_array($callbacks[0], []);
echo $value;
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies captured closure descriptor cleanup frees copied by-value capture slots.
#[test]
fn test_captured_closure_descriptor_cleanup_releases_owned_capture_slots() {
    let out = compile_and_run_with_gc_stats(
        r#"<?php
$prefix = "old";
$cb = function() use ($prefix): void {
};
$prefix = "new";
echo "done";
"#,
    );
    assert_eq!(out.stdout, "done");
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
}

/// Verifies that call user func array first class dynamic assoc args for variadic callback.
#[test]
fn test_call_user_func_array_first_class_dynamic_assoc_args_for_variadic_callback() {
    let out = compile_and_run(
        r#"<?php
function summarize($head, ...$rest) {
    echo $head;
    echo ":";
    foreach ($rest as $key => $value) {
        echo $key . "=" . $value . ";";
    }
}
$args = ["head" => 1, "x" => 2];
$cb = summarize(...);
call_user_func_array($cb, $args);
echo "|";
call_user_func_array(summarize(...), $args);
"#,
    );
    assert_eq!(out, "1:x=2;|1:x=2;");
}

/// Verifies that call user func array dynamic assoc args for returned callable signature.
#[test]
fn test_call_user_func_array_dynamic_assoc_args_for_returned_callable_signature() {
    let out = compile_and_run(
        r#"<?php
function make_callback(): callable {
    return function(string $prefix): int {
        echo $prefix;
        return 7;
    };
}

$args = ["prefix" => "abc"];
echo call_user_func_array(make_callback(), $args);
"#,
    );
    assert_eq!(out, "abc7");
}

/// Verifies that call user func array dynamic assoc args for returned untyped callable signature.
#[test]
fn test_call_user_func_array_dynamic_assoc_args_for_returned_untyped_callable_signature() {
    let out = compile_and_run(
        r#"<?php
function make_callback(): callable {
    return function($left, $right): int {
        return ($left * 10) + $right;
    };
}

$args = ["right" => 2, "left" => 1];
echo call_user_func_array(make_callback(), $args);
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies that call user func array dynamic assoc args for callable without static signature.
#[test]
fn test_call_user_func_array_dynamic_assoc_args_for_callable_without_static_signature() {
    let out = compile_and_run(
        r#"<?php
$callbacks = [
    function($left, $right): int {
        return ($left * 10) + $right;
    },
    function($right, $left): int {
        return ($right * 100) + $left;
    }
];
$idx = 0;
$cb = $callbacks[$idx];
$args = ["right" => 2, "left" => 1];
echo call_user_func_array($cb, $args);
"#,
    );
    assert_eq!(out, "12");
}

/// Verifies that call user func array dynamic assoc unknown signature boxes string return.
#[test]
fn test_call_user_func_array_dynamic_assoc_unknown_signature_boxes_string_return() {
    let out = compile_and_run(
        r#"<?php
$callbacks = [
    function($left, $right): string {
        return "sum:" . ($left + $right);
    },
    function($right, $left): string {
        return "alt:" . ($right + $left);
    }
];
$idx = 0;
$cb = $callbacks[$idx];
$args = ["right" => 2, "left" => 1];
echo call_user_func_array($cb, $args);
"#,
    );
    assert_eq!(out, "sum:3");
}

/// Verifies that call user func array dynamic indexed unknown signature boxes string return.
#[test]
fn test_call_user_func_array_dynamic_indexed_unknown_signature_boxes_string_return() {
    let out = compile_and_run(
        r#"<?php
$callbacks = [
    function($value): string {
        return "v:" . $value;
    },
];
$idx = 0;
$cb = $callbacks[$idx];
$args = [7];
echo call_user_func_array($cb, $args);
"#,
    );
    assert_eq!(out, "v:7");
}

/// Verifies that call user func array variadic float tail count.
#[test]
fn test_call_user_func_array_variadic_float_tail_count() {
    let out = compile_and_run(
        "<?php
        function count_parts(...$parts) {
            echo count($parts);
        }
        call_user_func_array(count_parts(...), [1.5, 2.5]);
        ",
    );
    assert_eq!(out, "2");
}

// A first-class callable invoked through `call_user_func_array($f, [$value])` receives a
// by-value temporary: PHP warns and the caller's `$value` stays 5.
/// Verifies that call user func array first class callable passes values by value.
#[test]
fn test_call_user_func_array_first_class_callable_passes_by_value() {
    let output = compile_and_run_capture(
        r#"<?php
function bump(&$n) {
    $n = $n + 1;
}

$f = bump(...);
$value = 5;
call_user_func_array($f, [$value]);
echo $value;
"#,
    );
    assert_eq!(output.stdout, "5");
    assert_eq!(
        output.stderr.matches("must be passed by reference, value given").count(),
        1,
        "stderr: {:?}",
        output.stderr
    );
}

// A string callback invoked through `call_user_func_array("bump", [$value])` receives a
// by-value temporary: PHP warns and the caller's `$value` stays 5.
/// Verifies that call user func array string callback passes values by value.
#[test]
fn test_call_user_func_array_string_callback_passes_by_value() {
    let output = compile_and_run_capture(
        r#"<?php
function bump(&$n) {
    $n = $n + 1;
}

$value = 5;
call_user_func_array("bump", [$value]);
echo $value;
"#,
    );
    assert_eq!(output.stdout, "5");
    assert_eq!(
        output.stderr.matches("must be passed by reference, value given").count(),
        1,
        "stderr: {:?}",
        output.stderr
    );
}

// A method callable invoked through `call_user_func_array($f, [$value])` receives a by-value
// temporary: PHP warns, `$value` stays 5, and the captured `$counter` is still used.
/// Verifies that call user func array method callable passes values by value.
#[test]
fn test_call_user_func_array_method_callable_passes_by_value_and_capture() {
    let output = compile_and_run_capture(
        r#"<?php
class Counter {
    public int $calls = 0;
    public function bump(&$n) {
        $this->calls++;
        $n = $n + 2;
    }
}

$counter = new Counter();
$f = $counter->bump(...);
$value = 5;
call_user_func_array($f, [$value]);
echo $value, "|", $counter->calls;
"#,
    );
    assert_eq!(output.stdout, "5|1");
    assert_eq!(
        output.stderr.matches("must be passed by reference, value given").count(),
        1,
        "stderr: {:?}",
        output.stderr
    );
}

/// An explicit `&$value` entry still binds the caller's cell, so the callback mutates it.
#[test]
fn test_call_user_func_array_explicit_references_mutate_callers() {
    let out = compile_and_run(
        r#"<?php
function addOne(int &$x): void { $x = $x + 1; }
$y = 5;
call_user_func_array('addOne', [&$y]);
$set = function (&$v) { $v = 2; };
$z = 5;
call_user_func_array($set, [&$z]);
echo $y, "|", $z;
"#,
    );
    assert_eq!(out, "6|2");
}

/// A plain literal array entry is a value copy for a by-reference callback: PHP warns and
/// leaves the caller's variable unchanged.
#[test]
fn test_call_user_func_array_literal_values_pass_by_value_with_warning() {
    let output = compile_and_run_capture(
        r#"<?php
function addOne(int &$x): void { $x = $x + 1; }
$a = 5;
call_user_func_array('addOne', [$a]);
$set = function (&$v) { $v = 2; };
$e = 5;
call_user_func_array($set, [$e]);
$arr = [$a];
call_user_func_array('addOne', $arr);
echo $a, "|", $e, "|", $arr[0];
"#,
    );
    assert_eq!(output.stdout, "5|5|5");
    assert_eq!(
        output.stderr.matches("must be passed by reference, value given").count(),
        3,
        "stderr: {:?}",
        output.stderr
    );
}

/// Verifies that call user func array dynamic args for by ref callback use temp cells.
#[test]
fn test_call_user_func_array_dynamic_args_for_by_ref_callback_use_temp_cells() {
    let out = compile_and_run(
        r#"<?php
function bump(&$n) {
    $n = $n + 1;
}

$value = 5;
$args = [$value];
call_user_func_array("bump", $args);
echo $value;
echo ":";
echo $args[0];
"#,
    );
    assert_eq!(out, "5:5");
}

/// Verifies descriptor-backed by-ref callbacks use the invoker for dynamic argument containers.
#[test]
fn test_call_user_func_array_descriptor_dynamic_by_ref_args_use_invoker_temp_cells() {
    let source = r#"<?php
$cb = function (&$n): void {
    $n = $n + 1;
};

$value = 5;
$args = [$value];
call_user_func_array($cb, $args);
echo $value;
echo ":";
echo $args[0];
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "5:5");

    let dir = make_cli_test_dir("elephc_cufa_descriptor_dynamic_by_ref_invoker");
    let (user_asm, _runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    assert!(
        user_asm.contains("cufa_descriptor_invoker_ready"),
        "descriptor-backed dynamic by-ref args should route through the descriptor invoker:\n{}",
        user_asm
    );
    let _ = fs::remove_dir_all(dir);
}

/// Verifies an array-shaped callable retains PHP's indexed receiver and method elements after it
/// crosses a generic `callable` parameter boundary.
#[test]
fn test_callable_parameter_array_guard_exposes_receiver_for_method_exists() {
    let out = compile_and_run(
        r#"<?php
class CallableArrayLoader {
    public function findFile(string $class): string { return $class; }
}
function inspect(callable $loader): void {
    echo is_array($loader) && method_exists($loader[0], 'findFile') ? 'yes' : 'no';
}
function makeLoader(): callable { return [new CallableArrayLoader(), 'findFile']; }
inspect(makeLoader());
"#,
    );
    assert_eq!(out, "yes");
}

// -- v0.8 constants --

// Tests `echo "a" . PHP_EOL . "b";` outputs "a\nb" (platform newline).
/// Verifies that PHP eol.
#[test]
fn test_php_eol() {
    let out = compile_and_run("<?php echo \"a\" . PHP_EOL . \"b\";");
    assert_eq!(out, "a\nb");
}

// Tests `echo PHP_OS;` outputs the platform-specific OS name (e.g. "Darwin" on macOS).
// The expected value is retrieved from `target().platform.php_os_name()`.
/// Verifies that PHP os.
#[test]
fn test_php_os() {
    let out = compile_and_run("<?php echo PHP_OS;");
    assert_eq!(out, target().platform.php_os_name());
}

/// Verifies `PHP_OS_FAMILY` reports the target operating-system family.
#[test]
fn test_php_os_family() {
    let out = compile_and_run("<?php echo PHP_OS_FAMILY;");
    assert_eq!(out, target().platform.php_os_family_name());
}

// Tests `echo DIRECTORY_SEPARATOR;` outputs "/" (Unix path separator). PHP on Unix
// uses "/" as the directory separator; Windows uses "\\".
/// Verifies that directory separator.
#[test]
fn test_directory_separator() {
    let out = compile_and_run("<?php echo DIRECTORY_SEPARATOR;");
    assert_eq!(out, "/");
}

/// Verifies that predefined constants remain valid with an explicit global namespace prefix.
#[test]
fn test_fully_qualified_predefined_constants() {
    let out = compile_and_run("<?php echo \\DIRECTORY_SEPARATOR;");
    assert_eq!(out, "/");
}

// -- v0.8 time / microtime --

// Tests `time()` returns a Unix timestamp greater than 1 billion (valid date after ~2001).
/// Verifies that time.
#[test]
fn test_time() {
    let out = compile_and_run("<?php $t = time(); if ($t > 1000000000) { echo \"ok\"; }");
    assert_eq!(out, "ok");
}

// Tests `microtime(true)` returns a float timestamp greater than 1 billion.
/// Verifies that microtime.
#[test]
fn test_microtime() {
    let out = compile_and_run("<?php $t = microtime(true); if ($t > 1000000000) { echo \"ok\"; }");
    assert_eq!(out, "ok");
}

// Tests `microtime()` / `microtime(false)` return the "0.NNNNNNNN sec" string form.
/// Verifies that the string form begins with "0." and carries the separating space at the fixed
/// position 10 (after "0." plus eight fractional digits), for both the omitted-argument and
/// explicit-`false` call shapes. Exercises the `__rt_microtime_str` runtime.
#[test]
fn test_microtime_string_form() {
    let out = compile_and_run("<?php
$s = microtime();
echo substr($s, 0, 2);
echo substr($s, 10, 1);
$f = microtime(false);
echo substr($f, 0, 2);
echo substr($f, 10, 1);
");
    assert_eq!(out, "0. 0. ");
}

// Tests `is_string`/`is_float` resolve the literal and non-literal `microtime()` flag.
/// Verifies that `microtime()` / `microtime(false)` are strings, `microtime(true)` is a float,
/// and a non-literal flag dispatches to the `string|float` Mixed box whose runtime tag the type
/// predicates read (`__rt_microtime_mixed` builds the string for a false flag and boxes the float
/// for a true flag).
#[test]
fn test_microtime_type_predicates() {
    let out = compile_and_run("<?php
echo is_string(microtime()) ? \"S\" : \"N\";
echo is_float(microtime(true)) ? \"F\" : \"N\";
echo is_string(microtime(false)) ? \"S\" : \"N\";
$flag = false;
echo is_string(microtime($flag)) ? \"S\" : \"N\";
$flag = true;
echo is_float(microtime($flag)) ? \"F\" : \"N\";
");
    assert_eq!(out, "SFSSF");
}

// -- v0.8 sleep / usleep --

// Tests `sleep(0)` succeeds (no-op sleep) and outputs "ok".
/// Verifies that sleep zero.
#[test]
fn test_sleep_zero() {
    let out = compile_and_run("<?php sleep(0); echo \"ok\";");
    assert_eq!(out, "ok");
}

// Tests `usleep(0)` succeeds (no-op microsecond sleep) and outputs "ok".
/// Verifies that usleep zero.
#[test]
fn test_usleep_zero() {
    let out = compile_and_run("<?php usleep(0); echo \"ok\";");
    assert_eq!(out, "ok");
}

// -- v0.8 getenv --

// Tests `getenv("HOME")` returns a non-empty string on the current platform.
/// Verifies that getenv home.
#[test]
fn test_getenv_home() {
    let out =
        compile_and_run("<?php $home = getenv(\"HOME\"); if (strlen($home) > 0) { echo \"ok\"; }");
    assert_eq!(out, "ok");
}

// Tests `strlen()` of a missing variable is 0, which holds whether the answer is
// `false` or `""` — those coerce alike, so this pins the length only. The
// difference between the two is pinned by
// `test_getenv_unset_is_false_but_empty_is_a_string` below.
/// Verifies that getenv nonexistent.
#[test]
fn test_getenv_nonexistent() {
    let out = compile_and_run(
        "<?php $missing = getenv(\"ELEPHC_NONEXISTENT_VAR_XYZ\"); echo strlen($missing);",
    );
    assert_eq!(out, "0");
}

/// Verifies unnamed, explicitly null, local-only, and dynamically nullable environment lookups.
#[test]
fn test_getenv_all_and_optional_forms() {
    let out = compile_and_run(
        r#"<?php
putenv("ELEPHC_GETENV_ALL_TEST=visible");
$all = getenv();
echo $all["ELEPHC_GETENV_ALL_TEST"], ":";
$again = getenv(null, true);
echo $again["ELEPHC_GETENV_ALL_TEST"], ":";
echo getenv("ELEPHC_GETENV_ALL_TEST", true), ":";
$names = [null, "ELEPHC_GETENV_ALL_TEST"];
$dynamic = getenv($names[$argc]);
echo is_array($dynamic) ? "array" : $dynamic;
putenv("ELEPHC_GETENV_ALL_TEST");
"#,
    );
    assert_eq!(out, "visible:visible:visible:visible");
}

// Tests that a variable which is NOT SET and one set to the empty string give
// different answers, which is the whole of what `getenv` is asked for.
/// Verifies an unset variable answers `false` and an empty one answers `""`.
///
/// PHP separates the two, and every "is this configured" check is written on
/// that separation: `getenv($name) !== false`. Collapsing them makes that test
/// true for every name, silently — no error, no warning, just the wrong branch.
///
/// `strlen()` cannot see the difference, which is why the existing
/// `test_getenv_nonexistent` kept passing against the bug: `strlen(false)` and
/// `strlen("")` are both 0. It takes `=== false` to tell them apart, so that is
/// what this asserts, in both directions and on one program — a variable that
/// IS set to the empty string is the case a fix in the wrong place breaks.
#[test]
fn test_getenv_unset_is_false_but_empty_is_a_string() {
    let out = compile_and_run(
        r#"<?php
putenv("ELEPHC_SET_BUT_EMPTY=");
$missing = getenv("ELEPHC_NONEXISTENT_VAR_XYZ");
$empty = getenv("ELEPHC_SET_BUT_EMPTY");
echo $missing === false ? "unset:false" : "unset:string";
echo " ";
echo $empty === false ? "empty:false" : "empty:string";
echo " ";
echo $missing !== false ? "idiom:taken" : "idiom:not-taken";
"#,
    );
    assert_eq!(out, "unset:false empty:string idiom:not-taken");
}

// Tests that boxing a getenv result leaks nothing across repeated calls.
/// Verifies every boxed `getenv` value is released, in a loop.
///
/// Boxing allocates: a Mixed cell per call, plus the heap copy of the value.
/// Getting the release wrong leaks one of each per call, which a loop turns
/// from a curiosity into a program that grows without bound.
///
/// What this does NOT verify, and no test here can: that the value is COPIED
/// out of the environment block rather than borrowed. Removing the copy leaves
/// this test green, because a free of a foreign pointer is range-rejected
/// rather than fatal — so the copy's justification is written where the copy is,
/// not asserted here. Claiming otherwise would be a test that passes against its
/// own bug.
///
/// `HOME` is read rather than a variable this program sets. `putenv` allocates
/// permanently ON PURPOSE — it hands libc a pointer libc keeps — so it reports
/// as one live block at exit and would mask exactly what is being measured here.
/// That is worth knowing before reading any heap number near an environment
/// call: measured on its own, `putenv` alone is `allocs=1 frees=0`.
#[test]
fn test_getenv_result_owns_its_bytes_and_leaks_nothing() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$seen = 0;
for ($i = 0; $i < 8; $i++) {
    $value = getenv("HOME");
    if ($value === false) { echo "HOME unexpectedly unset"; }
    else { $seen = $seen + strlen($value); }
}
$missing = getenv("ELEPHC_NONEXISTENT_VAR_XYZ");
echo $seen > 0 ? "read" : "empty";
echo $missing === false ? " unset" : " set";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "read unset");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// Tests `getenv()` with no argument: the whole environment as an array.
/// Verifies the no-argument form answers an array holding every variable.
///
/// Written around `putenv` rather than a variable the test runner happens to
/// export, so the assertion holds under any environment — and because reading a
/// variable set AFTER the program started is the case that separates a live
/// lookup from a snapshot. libc may reallocate the entry vector when a variable
/// is added, so the `envp` handed to `main` goes stale; `php -n` reports the
/// addition and so must this.
#[test]
fn test_getenv_with_no_argument_is_the_whole_environment() {
    let out = compile_and_run(
        r#"<?php
putenv("ELEPHC_WHOLE_ENV_PROBE=present");
$all = getenv();
echo is_array($all) ? "array" : "not-array";
echo ":", $all["ELEPHC_WHOLE_ENV_PROBE"] ?? "missing";
echo ":", count($all) > 1 ? "many" : "few";
// The FIRST `=` separates name from value; a value may contain more of them.
putenv("ELEPHC_EQUALS_PROBE=a=b=c");
echo ":", getenv()["ELEPHC_EQUALS_PROBE"] ?? "missing";
"#,
    );
    assert_eq!(out, "array:present:many:a=b=c");
}

/// Verifies a null name, including the named-only `local_only` form, is the whole environment.
///
/// PHP's signature is `getenv(?string $name = null, bool $local_only = false)`. Selecting
/// the array form only when the instruction has zero operands rejected `getenv(null)`,
/// `getenv(null, true)`, and `getenv(local_only: true)` as a string lookup of Void.
#[test]
fn test_getenv_null_name_is_the_whole_environment() {
    let out = compile_and_run(
        r#"<?php
putenv("ELEPHC_NULL_ENV_PROBE=present");
echo is_array(getenv(null)) ? "n" : "x";
echo is_array(getenv(null, true)) ? "nt" : "x";
echo is_array(getenv(local_only: true)) ? "lo" : "x";
echo ":", getenv(null)["ELEPHC_NULL_ENV_PROBE"] ?? "missing";
echo ":", getenv("ELEPHC_NULL_ENV_PROBE", true);
"#,
    );
    assert_eq!(out, "nntlo:present:present");
}

/// Verifies runtime nullable names survive direct, named, spread, and callable argument lowering.
#[test]
fn test_getenv_runtime_nullable_names() {
    let out = compile_and_run(
        r#"<?php
function read_env(?string $name): mixed { return getenv($name); }
function read_named(?string $name): mixed { return getenv(local_only: true, name: $name); }
function read_spread(?string $name): mixed { return getenv(...["name" => $name]); }
function read_callable(callable $fn, ?string $name): mixed { return $fn($name); }
putenv("ELEPHC_NULLABLE_ENV=present");
foreach ([null, "ELEPHC_NULLABLE_ENV", "ELEPHC_NULLABLE_ENV_MISSING"] as $name) {
    $direct = read_env($name);
    $named = read_named($name);
    $spread = read_spread($name);
    $callable = read_callable(getenv(...), $name);
    foreach ([$direct, $named, $spread, $callable] as $value) {
        echo is_array($value) ? $value["ELEPHC_NULLABLE_ENV"] : ($value === false ? "missing" : $value);
        echo ":";
    }
}
"#,
    );
    assert_eq!(out, "present:present:present:present:present:present:present:present:missing:missing:missing:missing:");
}

// Tests that `$_ENV` and `$_SERVER` carry what PHP's CLI SAPI puts in them, and
// that a later `putenv` does NOT reach them.
/// Verifies a CLI program finds its environment in both superglobals.
///
/// Measured against `php -d variables_order=GPCSE` on a script file: `$_ENV` equals
/// `getenv()`, and `$_SERVER` holds the same environment plus nine keys of its own.
/// They were seeded EMPTY before, which read as "not set" to any program that looked.
///
/// The `putenv` half is the asymmetry PHP actually has, and it is easy to get
/// wrong in either direction: `getenv()` reads the live environment and reports
/// the addition, while `$_ENV` and `$_SERVER` are SNAPSHOTS taken before the
/// program ran and do not. Measured, not assumed — `php -n` answers
/// `absent-de-ENV` and `seen` to the same pair.
///
/// `$_SERVER['argv']` is asserted because it has no substitute in a CLI program,
/// and `DOCUMENT_ROOT` because PHP leaves it EMPTY off-web rather than absent —
/// those are different answers to `array_key_exists`.
#[test]
fn test_cli_superglobals_carry_the_environment() {
    let output = compile_and_run_capture_with_ini(
        r#"<?php
echo count($_ENV) > 0 ? "env-filled" : "env-empty";
echo ":", count($_SERVER) > count($_ENV) ? "server-has-more" : "server-not-more";
putenv("ELEPHC_SUPERGLOBAL_PROBE=seen");
echo ":", $_ENV["ELEPHC_SUPERGLOBAL_PROBE"] ?? "not-in-env";
echo ":", $_SERVER["ELEPHC_SUPERGLOBAL_PROBE"] ?? "not-in-server";
echo ":", getenv("ELEPHC_SUPERGLOBAL_PROBE");
echo ":", array_key_exists("argv", $_SERVER) ? "argv" : "no-argv";
echo ":", array_key_exists("argc", $_SERVER) ? "argc" : "no-argc";
echo ":", array_key_exists("DOCUMENT_ROOT", $_SERVER) ? "root" : "no-root";
echo ":", $_SERVER["DOCUMENT_ROOT"];
echo ":", is_int($_SERVER["REQUEST_TIME"]) ? "int-time" : "not-int";
// The request superglobals stay empty in CLI, as they are in PHP.
echo ":", count($_GET) + count($_POST) + count($_COOKIE) + count($_FILES);
"#,
        &[("variables_order".to_string(), "GPCSE".to_string())],
    );
    assert_eq!(
        output.stdout,
        "env-filled:server-has-more:not-in-env:not-in-server:seen:argv:argc:root::int-time:0"
    );
}

/// Verifies `getenv` releases an owned temporary used as the variable name.
#[test]
fn test_getenv_releases_owned_temporary_name() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$missing = 0;
for ($i = 0; $i < 8; $i++) {
    $value = getenv(strtr("ELEPHC_GETENV_TEMP_REGRESSI0N_801", "0", "O"));
    if ($value === false) { $missing = $missing + 1; }
}
echo $missing;
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "8");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// Tests `putenv("ELEPHC_TEST_VAR=hello")` followed by `getenv("ELEPHC_TEST_VAR")`
// returns "hello". Verifies environment variable set/get round-trip.
/// Verifies that putenv.
#[test]
fn test_putenv() {
    let out = compile_and_run(
        r#"<?php
putenv("ELEPHC_TEST_VAR=hello");
echo getenv("ELEPHC_TEST_VAR");
"#,
    );
    assert_eq!(out, "hello");
}

/// Verifies empty and leading-equals assignments throw PHP's exact catchable `ValueError`.
#[test]
fn test_putenv_rejects_invalid_assignment_syntax() {
    let out = compile_and_run(
        r#"<?php
function probe_putenv_syntax(string $assignment): void {
    try {
        putenv($assignment);
        echo "accepted";
    } catch (ValueError $error) {
        echo get_class($error) . "|" . $error->getMessage();
    }
    echo "\n";
}
probe_putenv_syntax("");
probe_putenv_syntax("=");
probe_putenv_syntax("=value");
"#,
    );
    assert_eq!(
        out,
        "ValueError|putenv(): Argument #1 ($assignment) must have a valid syntax\n".repeat(3)
    );
}

/// Verifies that `putenv("NAME")` without an equals sign removes the variable,
/// matching PHP rather than leaving the previous value in the environment.
#[test]
fn test_putenv_without_equals_unsets_variable() {
    let out = compile_and_run(
        r#"<?php
putenv("ELEPHC_TEST_UNSET=before");
echo getenv("ELEPHC_TEST_UNSET") === "before" ? "set:" : "bad:";
echo putenv("ELEPHC_TEST_UNSET") ? "unset:" : "failed:";
echo getenv("ELEPHC_TEST_UNSET") === false ? "missing" : "present";
"#,
    );
    assert_eq!(out, "set:unset:missing");
}

/// Verifies long environment names can be removed around and beyond the C-string scratch limit.
/// Uses libc getenv through FFI so lookup uses an allocated C string for the full name.
#[test]
fn test_putenv_without_equals_unsets_long_names() {
    let out = compile_and_run(
        r#"<?php
extern function getenv(string $name): ptr;
foreach ([4095, 4096, 4097, 8192] as $length) {
    $name = str_repeat("X", $length);
    echo putenv($name . "=before") ? "set:" : "bad:";
    echo ptr_is_null(getenv($name)) ? "bad:" : "present:";
    echo \PUTENV(assignment: $name) ? "unset:" : "failed:";
    echo ptr_is_null(getenv($name)) ? "missing:" : "bad:";
    echo putenv($name) ? "absent;" : "failed;";
}
"#,
    );
    assert_eq!(out, "set:present:unset:missing:absent;".repeat(4));
}

// -- v0.8 phpversion / php_uname --

// Tests `phpversion()` returns the PHP LANGUAGE version of the compile target, not elephc's
// own package version. The default `--php-version` is 8.5, and elephc reports the profile's
// `8.<minor>.0` form (reference PHP 8.5.6 reports `8.5.6`) — the same deliberate `.0`
// divergence `opcache_get_configuration()['version']['version']` makes. See
// `web_prelude::PhpVersion::version_string`.
/// Verifies that phpversion.
#[test]
fn test_phpversion() {
    let out = compile_and_run("<?php echo phpversion();");
    assert_eq!(out, "8.5.0");
}

// Tests `phpversion($extension)` reports the same version for a loaded extension and `false`
// for an unknown one. Reference PHP 8.5.6 verified: `phpversion('json')` is `'8.5.6'` (every
// bundled extension reports the interpreter's version) and `phpversion('nope_xyz')` is
// `false`. Matching is case-insensitive there too, so `Core`/`core` must agree.
/// Verifies that phpversion with an extension name.
#[test]
fn test_phpversion_extension() {
    let out = compile_and_run(
        r#"<?php
var_dump(phpversion("json"));
var_dump(phpversion("Core"));
var_dump(phpversion("core"));
var_dump(phpversion("nope_xyz"));
var_dump(phpversion("json") === phpversion());
"#,
    );
    assert_eq!(
        out,
        "string(5) \"8.5.0\"\nstring(5) \"8.5.0\"\nstring(5) \"8.5.0\"\nbool(false)\nbool(true)\n"
    );
}

// Tests `php_uname()` and `php_uname("a")` return identical strings (default "a" mode).
/// Verifies that PHP uname.
#[test]
fn test_php_uname() {
    let out = compile_and_run(
        r#"<?php
$default = php_uname();
$explicit = php_uname("a");
echo $default === $explicit ? "same" : "different";
"#,
    );
    assert_eq!(out, "same");
}

// Tests `php_uname()` modes "s", "n", "r", "v", "m", and "a" all return non-empty strings,
// and mode "a" contains the values from all other modes. Verifies each component is present
// in the full "a" output.
/// Verifies that PHP uname modes.
#[test]
fn test_php_uname_modes() {
    let out = compile_and_run(
        r#"<?php
$sys = php_uname("s");
$node = php_uname("n");
$release = php_uname("r");
$version = php_uname("v");
$machine = php_uname("m");
$all = php_uname("a");
echo $sys . "\n";
if (
    strlen($node) > 0 &&
    strlen($release) > 0 &&
    strlen($version) > 0 &&
    strlen($machine) > 0 &&
    str_contains($all, $sys) &&
    str_contains($all, $node) &&
    str_contains($all, $release) &&
    str_contains($all, $version) &&
    str_contains($all, $machine)
) {
    echo "ok";
} else {
    echo "bad";
}
"#,
    );
    assert_eq!(out, format!("{}\nok", target().platform.php_os_name()));
}

// Tests that `php_uname("sn")` (2-character mode string) fails at runtime with a
// "must be a single character" error.
/// Verifies that PHP uname rejects invalid mode length at runtime.
#[test]
fn test_php_uname_rejects_invalid_mode_length_at_runtime() {
    let err = compile_and_run_expect_runtime_error(r#"<?php $mode = "sn"; echo php_uname($mode);"#);
    assert!(err.contains("php_uname(): Argument #1 ($mode) must be a single character"));
}

// Tests that `php_uname("x")` (valid length but invalid mode character) fails at runtime
// with a "must be one of" error.
/// Verifies that PHP uname rejects invalid mode value at runtime.
#[test]
fn test_php_uname_rejects_invalid_mode_value_at_runtime() {
    let err = compile_and_run_expect_runtime_error(r#"<?php $mode = "x"; echo php_uname($mode);"#);
    assert!(err.contains("php_uname(): Argument #1 ($mode) must be one of"));
}

// -- v0.8 exec / shell_exec / system / passthru --

// Tests `shell_exec("echo hello")` returns "hello" (trimmed).
/// Verifies that shell exec.
#[test]
fn test_shell_exec() {
    let out = compile_and_run("<?php $out = shell_exec(\"echo hello\"); echo trim($out);");
    assert_eq!(out, "hello");
}

// Tests `exec("echo test")` returns only the last line "test" (trimmed).
/// Verifies that exec.
#[test]
fn test_exec() {
    let out = compile_and_run("<?php $out = exec(\"echo test\"); echo trim($out);");
    assert_eq!(out, "test");
}

/// Verifies `exec()` and `passthru()` store the raw wait status of a signal-killed command, as php does.
#[test]
fn test_exec_result_code_of_a_signal_killed_command() {
    let out = compile_and_run(
        r#"<?php
exec('kill -9 $$', $lines, $code);
var_dump($code);
exec('exit 3', $lines, $code);
var_dump($code);
passthru('kill -15 $$', $code);
var_dump($code);
"#,
    );
    assert_eq!(out, "int(9)\nint(3)\nint(15)\n");
}

// Tests `system("echo hi")` outputs "hi\n" (writes directly to stdout).
/// Verifies that system.
#[test]
fn test_system() {
    let out = compile_and_run("<?php system(\"echo hi\");");
    assert_eq!(out, "hi\n");
}

// Tests `passthru("echo bye")` outputs "bye\n" (writes directly to stdout, like system).
/// Verifies that passthru.
#[test]
fn test_passthru() {
    let out = compile_and_run("<?php passthru(\"echo bye\");");
    assert_eq!(out, "bye\n");
}

/// Verifies `error_log()` applies PHP string coercion to a gradual message operand.
#[test]
fn test_error_log_coerces_mixed_message() {
    let out = compile_and_run(
        r#"<?php
function logMixed(mixed $message): bool {
    return error_log($message);
}
echo logMixed("mixed-message") ? "ok" : "failed";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `header_remove()` accepts a gradual name and applies weak string coercion.
#[test]
fn test_header_remove_coerces_mixed_name() {
    let out = compile_and_run(
        r#"<?php
function removeHeader(mixed $name): void {
    header_remove($name);
}
removeHeader("X-Elephc-Test");
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies a null-coalesced nullable status code reaches `header()` as an integer.
#[test]
fn test_header_accepts_narrowed_nullable_response_code() {
    let out = compile_and_run(
        r#"<?php
function sendStatus(?int $code = null): void {
    $code ??= 201;
    header('X-Test: value', true, $code);
    echo $code;
}
sendStatus();
"#,
    );
    assert_eq!(out, "201");
}
