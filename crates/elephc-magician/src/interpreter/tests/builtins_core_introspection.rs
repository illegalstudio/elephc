//! Purpose:
//! Interpreter regression tests for PHP Core runtime and declaration introspection.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - Cases cover stacks, nested handlers, constants, functions, scope values, and mangled keys.

use super::super::*;
use super::support::*;

/// Portable Core constants preserve literal types and special lookup in standalone eval.
#[test]
fn execute_program_core_constants_preserve_literal_types() {
    let program = parse_fragment(br#"
$constants = get_defined_constants(true);
echo PHP_FLOAT_DIG, ":", PHP_OUTPUT_HANDLER_STDFLAGS, ":", UPLOAD_ERR_EXTENSION, ":";
echo constant("tRuE") === true ? "true:" : "bad:";
echo constant("False") === false ? "false:" : "bad:";
echo constant("null") === null ? "null:" : "bad:";
echo defined("true") && defined("FALSE") && defined("Null") ? "defined:" : "bad:";
echo $constants["Core"]["PHP_DEBUG"] === false ? "bool:" : "bad:";
echo array_key_exists("NULL", $constants["Core"]) ? "present" : "bad";
return $constants["Core"]["NULL"];
"#).expect("parse Core constants");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let result = execute_program(&program, &mut scope, &mut values).expect("execute Core constants");
    assert_eq!(values.output, "15:112:8:true:false:null:defined:bool:present");
    assert_eq!(values.get(result), FakeValue::Null);
}

/// Flat inventories allocate only their returned hash, never an abandoned user-category hash.
#[test]
fn execute_program_flat_constant_inventory_has_no_unused_category() {
    for argument in ["", "false"] {
        let source = format!(
            "define('INVENTORY_USER', 42); return get_defined_constants({argument});"
        );
        let program = parse_fragment(source.as_bytes()).expect("parse flat inventory");
        let mut scope = ElephcEvalScope::new();
        let mut values = FakeOps::default();
        let result = execute_program(&program, &mut scope, &mut values)
            .expect("execute flat inventory");
        let arrays = values.values.values()
            .filter(|value| matches!(value, FakeValue::Assoc(_)))
            .count();
        assert_eq!(arrays, 1, "get_defined_constants({argument}) abandoned a category");
        let FakeValue::Assoc(entries) = values.get(result) else {
            panic!("constant inventory must be associative");
        };
        let user = entries.iter().find(|(key, _)| key == &FakeKey::String("INVENTORY_USER".into()))
            .expect("flat inventory includes user constants").1;
        assert_eq!(values.get(user), FakeValue::Int(42));
    }
}

/// Eval-defined namespaced constants keep their declared spelling in inventories.
#[test]
fn execute_program_namespaced_constant_inventory_keeps_declared_spelling() {
    let program = parse_fragment(br#"
define('App\FLAG', 42);
$flat = get_defined_constants();
$categorized = get_defined_constants(true);
echo $flat['App\FLAG'], ':', $categorized['user']['App\FLAG'];
"#).expect("parse namespaced constant inventory");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("execute namespaced constant");
    assert_eq!(values.output, "42:42");
}

/// Thin eval agrees with the native bridge on null masks and restoring an empty stack.
#[test]
fn execute_program_preserves_null_handler_mask_and_clears_empty_restore() {
    let program = parse_fragment(br#"
function nullHandler($level, $message) {
    echo "N"; set_error_handler(null, E_NOTICE); return true;
}
error_reporting(0);
set_error_handler("nullHandler", E_USER_WARNING);
trigger_error("one", E_USER_WARNING);
trigger_error("two", E_USER_WARNING);
restore_error_handler(); restore_error_handler(); restore_error_handler();
function popHandler($level, $message) {
    echo "P"; restore_error_handler(); return true;
}
set_error_handler("popHandler", E_USER_WARNING);
trigger_error("one", E_USER_WARNING);
restore_error_handler();
trigger_error("two", E_USER_WARNING);
return true;
"#).expect("parse handler edge cases");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("execute handler edge cases");
    assert_eq!(values.output, "NNP");
    assert!(values.warnings.is_empty());
}

/// The standalone interpreter restores suspended handlers on normal return and exceptions.
#[test]
fn execute_program_suspends_reentrant_error_handlers() {
    let program = parse_fragment(br#"
function handler($level, $message) {
    echo $message, ":";
    if ($message === "outer") { trigger_error("inner", E_USER_WARNING); }
    if ($message === "throw") { throw new Exception("handler"); }
    return true;
}
error_reporting(0);
set_error_handler("handler");
trigger_error("outer", E_USER_WARNING);
try { trigger_error("throw", E_USER_WARNING); } catch (Exception $e) { echo "caught:"; }
trigger_error("later", E_USER_WARNING);
return true;
"#).expect("parse suspension fixture");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("run suspension fixture");
    assert_eq!(values.output, "outer:throw:caught:later:");
    assert!(values.warnings.is_empty());
}

/// The pure interpreter reads its local error-handler stack through `get_error_handler()`.
#[test]
fn execute_program_get_error_handler_reads_local_handler_stack() {
    let program = parse_fragment(br#"
function first_getter_handler($level, $message) { return true; }
function probing_getter_handler($level, $message) {
    echo is_null(get_error_handler()) ? "inner-null|" : "bad|";
    return true;
}
error_reporting(0);
echo is_null(get_error_handler()) ? "N|" : "bad|";
set_error_handler("first_getter_handler");
echo get_error_handler() === "first_getter_handler" ? "S|" : "bad|";
$closure = function($level, $message) { return true; };
set_error_handler($closure);
echo get_error_handler() === $closure ? "C|" : "bad|";
set_error_handler(null);
echo is_null(get_error_handler()) ? "n|" : "bad|";
restore_error_handler();
echo get_error_handler() === $closure ? "c|" : "bad|";
restore_error_handler();
echo get_error_handler() === "first_getter_handler" ? "s|" : "bad|";
set_error_handler("probing_getter_handler", E_USER_WARNING);
trigger_error("probe", E_USER_WARNING);
$copy = get_error_handler();
restore_error_handler();
restore_error_handler();
echo is_null(get_error_handler()) ? "N|" : "bad|";
echo $copy(E_USER_NOTICE, "direct") ? "called|" : "bad|";
echo call_user_func("get_error_handler") === null ? "u|" : "bad|";
$name = "get_error_handler";
echo $name() === null ? "d" : "bad";
return true;
"#).expect("parse getter fixture");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute getter fixture");
    assert_eq!(values.output, "N|S|C|n|c|s|inner-null|N|inner-null|called|u|d");
    assert!(values.warnings.is_empty());
}

/// The pure interpreter reads its local exception-handler stack through `get_exception_handler()`.
#[test]
fn execute_program_get_exception_handler_reads_local_handler_stack() {
    let program = parse_fragment(br#"
function first_getter_exception_handler($exception) {}
echo is_null(get_exception_handler()) ? "N|" : "bad|";
set_exception_handler("first_getter_exception_handler");
echo get_exception_handler() === "first_getter_exception_handler" ? "S|" : "bad|";
$closure = function($exception) { echo "closure|"; };
set_exception_handler($closure);
echo get_exception_handler() === $closure ? "C|" : "bad|";
$copy = get_exception_handler(...);
$kept = $copy();
set_exception_handler(null);
echo is_null(get_exception_handler()) ? "n|" : "bad|";
restore_exception_handler();
restore_exception_handler();
echo get_exception_handler() === "first_getter_exception_handler" ? "s|" : "bad|";
restore_exception_handler();
echo is_null(call_user_func_array("get_exception_handler", [])) ? "N|" : "bad|";
$kept(new Exception("manual"));
return true;
"#).expect("parse exception getter fixture");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute exception getter fixture");
    assert_eq!(values.output, "N|S|C|n|s|N|closure|");
    assert!(values.warnings.is_empty());
}

/// Verifies eval error masks, nested handlers, callback arguments, and restoration.
#[test]
fn execute_program_dispatches_error_reporting_and_user_handlers() {
    let program = parse_fragment(
        br#"function first_handler($level, $message, $file, $line) {
    echo "first:" . $level . ":" . $message . ":" . $line . "|";
    return true;
}
function second_handler($level, $message) {
    echo "second:" . $message . "|";
    return true;
}
echo error_reporting() . "|";
echo error_reporting(1234) . "|";
echo error_reporting() . "|";
echo is_null(set_error_handler("first_handler", E_USER_WARNING)) ? "null|" : "bad|";
$previous = set_error_handler("second_handler", E_USER_WARNING);
echo is_string($previous) ? $previous . "|" : "bad|";
trigger_error("two", E_USER_WARNING);
restore_error_handler();
user_error("one", E_USER_WARNING);
restore_error_handler();
return error_reporting(null);"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/core.php", "/tmp", 42);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");


    assert_eq!(
        values.output,
        "30719|30719|1234|null|first_handler|second:two|first:512:one:42|"
    );
    assert_eq!(values.get(result), FakeValue::Int(1234));
    assert!(values.warnings.is_empty());
}

/// Verifies an unhandled eval `E_USER_ERROR` emits PHP's diagnostic and reports a fatal status.
#[test]
fn execute_program_reports_unhandled_user_error_as_fatal() {
    let program = parse_fragment(br#"trigger_error("boom", E_USER_ERROR); return true;"#)
        .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/eval-fatal.php", "/tmp", 17);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values);

    assert_eq!(result, Err(EvalStatus::UserFatal));
    assert_eq!(
        values.warnings,
        ["Fatal error: boom in /tmp/eval-fatal.php on line 17\n"]
    );
}

/// Verifies a suppressing eval handler may recover from `E_USER_ERROR` like PHP.
#[test]
fn execute_program_allows_handler_to_suppress_user_error() {
    let program = parse_fragment(
        br#"function suppress_fatal($level, $message) {
    echo $level . ":" . $message . "|";
    return true;
}
set_error_handler("suppress_fatal", E_USER_ERROR);
echo trigger_error("handled", E_USER_ERROR) ? "alive" : "bad";
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "256:handled|alive");
    assert_eq!(values.get(result), FakeValue::Bool(true));
    assert!(values.warnings.is_empty());
}

/// Verifies eval rejects engine error levels with a catchable PHP `ValueError`.
#[test]
fn execute_program_rejects_non_user_trigger_error_level() {
    let program = parse_fragment(
        br#"try {
    trigger_error("invalid", E_WARNING);
} catch (ValueError $error) {
    echo $error->getMessage();
}
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "trigger_error(): Argument #2 ($error_level) must be one of E_USER_ERROR, E_USER_WARNING, E_USER_NOTICE, or E_USER_DEPRECATED"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies pure eval exception-handler registration preserves PHP callback stack results.
#[test]
fn execute_program_stacks_and_restores_exception_handlers() {
    let program = parse_fragment(
        br#"function first_exception_handler($exception) {}
function second_exception_handler($exception) {}
echo is_null(set_exception_handler("first_exception_handler")) ? "N|" : "bad|";
echo set_exception_handler("second_exception_handler") === "first_exception_handler" ? "P|" : "bad|";
echo restore_exception_handler() ? "R|" : "bad|";
echo set_exception_handler(null) === "first_exception_handler" ? "F|" : "bad|";
echo restore_exception_handler() ? "R" : "bad";
return true;"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");

    assert_eq!(values.output, "N|P|R|F|R");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies stack frames include the active function, arguments, source metadata, and limits.
///
/// The fragment runs as `eval()`'d code called from `/tmp/trace.php` line 19, so a frame's file
/// is php's `FILE(LINE) : eval()'d code` spelling. `php -n` 8.5 prints
/// `#0 /tmp/trace.php(19) : eval()'d code(9): traced(7)` and reports line 9. The fragment is
/// parsed and entered the way `execute_parsed_eval` runs one: with source-line markers, inside
/// the eval'd-code site.
#[test]
fn execute_program_materializes_and_prints_backtraces() {
    let program = crate::parser::parse_eval_fragment(
        br#"function traced($value) {
    $trace = debug_backtrace();
    echo $trace[0]["function"] . ":" . $trace[0]["args"][0] . ":" . $trace[0]["line"] . "|";
    $ignored = debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS, 1);
    echo isset($ignored[0]["args"]) ? "bad|" : "ignored|";
    debug_print_backtrace(0, 1);
}

traced(7);
return function_exists("debug_backtrace");"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/trace.php", "/tmp", 19);
    context.enter_eval_code_site();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");

    assert_eq!(
        values.output,
        "traced:7:9|ignored|#0 /tmp/trace.php(19) : eval()'d code(9): traced(7)\n"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies eval printed backtraces use PHP byte escaping for string arguments.
///
/// `php -n` 8.5 prints `escaped_trace('a\\b\nc\t\x01\xC3\xA9')` for the same string. The file
/// spelling and call-site line follow `execute_program_materializes_and_prints_backtraces`.
#[test]
fn execute_program_escapes_printed_backtrace_string_arguments() {
    let program = crate::parser::parse_eval_fragment(
        br#"function escaped_trace($value) {
    debug_print_backtrace(0, 1);
}
$escaped = "a\\b\nc\t" . chr(1) . chr(195) . chr(169);
escaped_trace($escaped);
return true;"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/escaped-trace.php", "/tmp", 7);
    context.enter_eval_code_site();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");

    assert_eq!(
        values.output,
        "#0 /tmp/escaped-trace.php(7) : eval()'d code(5): escaped_trace('a\\\\b\\nc\\t\\x01\\xC3\\xA9')\n"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies nested eval method frames preserve class, object, call type, arguments, and limits.
///
/// A negative limit selects no frame (`php -n` 8.5 counts `0`). `php -n` 8.5 prints the two
/// frames at `eval()'d code(6)` and `eval()'d code(3)`, the lines of the calls; with no
/// per-statement line markers in an eval fragment, a frame entered from a method body reports
/// that method's declaration line (5 and 2) instead -- the same known gap as the call-site line
/// in `execute_program_materializes_and_prints_backtraces`. php also counts a fourth frame, the
/// `eval()` itself, which this harness does not enter.
#[test]
fn execute_program_materializes_nested_method_backtraces() {
    let program = parse_fragment(
        br#"class EvalTraceFrames {
    public function outer($value) {
        self::middle($value + 1);
    }
    public static function middle($value) {
        (new EvalTraceFrames())->inner($value + 1);
    }
    public function inner($value) {
        $trace = debug_backtrace();
        echo count($trace) . ":";
        echo $trace[0]["function"] . ":" . $trace[0]["class"] . ":" . $trace[0]["type"] . ":";
        echo is_object($trace[0]["object"]) ? "object:" : "bad:";
        echo $trace[0]["args"][0] . "|";
        echo $trace[1]["function"] . ":" . $trace[1]["class"] . ":" . $trace[1]["type"] . ":";
        echo isset($trace[1]["object"]) ? "bad:" : "static:";
        echo $trace[1]["args"][0] . "|";
        echo $trace[2]["function"] . ":" . $trace[2]["class"] . ":" . $trace[2]["type"] . ":";
        echo is_object($trace[2]["object"]) ? "object:" : "bad:";
        echo $trace[2]["args"][0] . "|";
        $withoutObject = debug_backtrace(0, 1);
        echo isset($withoutObject[0]["object"]) ? "bad|" : "no-object|";
        echo count(debug_backtrace(0, -1)) . "|";
        debug_print_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS, 2);
    }
}
(new EvalTraceFrames())->outer(2);
return true;"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/nested-trace.php", "/tmp", 31);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");

    assert_eq!(
        values.output,
        "3:inner:EvalTraceFrames:->:object:4|middle:EvalTraceFrames::::static:3|outer:EvalTraceFrames:->:object:2|no-object|0|#0 /tmp/nested-trace.php(31) : eval()'d code(5): EvalTraceFrames->inner()\n#1 /tmp/nested-trace.php(31) : eval()'d code(2): EvalTraceFrames::middle()\n"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies declaration, scope, extension, include, and visibility-mangled introspection.
///
/// `paths:` is php's answer too: `php -n` 8.5 lists `PHP_MAXPATHLEN` under `Core` (and
/// `PATH_SEPARATOR` under `standard`), and the shared catalog now carries `PHP_MAXPATHLEN`.
/// The protected and private values come from the eval object's property overlay, where
/// `get_mangled_object_vars()` read only the public slot mirror and printed them empty.
#[test]
fn execute_program_materializes_core_introspection_arrays() {
    let program = parse_fragment(
        br#"define("LOCAL_CONSTANT", 9);
function local_function() {}
class IntrospectionBag {
    public $open = 1;
    protected $guarded = 2;
    private $secret = 3;
}
$local = 7;
$vars = get_defined_vars();
$callbackVars = call_user_func("get_defined_vars");
$arrayCallbackVars = call_user_func_array("GET_DEFINED_VARS", []);
$constants = get_defined_constants(true);
$functions = get_defined_functions();
$includeDisabled = get_defined_functions(false);
$extension = get_extension_funcs("cOrE");
$mangled = get_mangled_object_vars(new IntrospectionBag());
echo $vars["local"] . ":" . $callbackVars["local"] . ":";
echo $arrayCallbackVars["local"] . ":" . $constants["user"]["LOCAL_CONSTANT"] . ":";
echo $constants["Core"]["PHP_INT_SIZE"] . ":";
echo $constants["Core"]["PHP_FLOAT_MAX"] > 1.0 ? "float:" : "bad-float:";
echo $constants["Core"]["PHP_MAXPATHLEN"] > 0 ? "paths:" : "bad-paths:";
echo in_array("local_function", $functions["user"]) ? "function:" : "bad:";
echo count($functions["internal"]) === count($includeDisabled["internal"])
    && count($functions["user"]) === count($includeDisabled["user"])
    && in_array("local_function", $includeDisabled["user"])
    ? "flag:" : "bad-flag:";
echo in_array("debug_backtrace", $extension) ? count($extension) . ":" : "bad:";
$protected = chr(0) . "*" . chr(0) . "guarded";
$private = chr(0) . "IntrospectionBag" . chr(0) . "secret";
echo $mangled["open"] . ":" . $mangled[$protected] . ":";
echo $mangled[$private] . ":";
$included = get_included_files();
$required = get_required_files();
echo count($included) === 3
    && count($required) === 3
    && $included[0] === $required[0]
    && $included[1] === $required[1]
    && $included[2] === $required[2]
    ? "files" : "bad";
return get_extension_funcs("missing");"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    context.set_call_site("/tmp/main.php", "/tmp", 1);
    context.mark_included_file("/tmp/included.php");
    context.mark_included_file("/tmp/required.php");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");

    assert_eq!(
        values.output,
        "7:7:7:9:8:float:paths:function:flag:62:1:2:3:files"
    );
    assert_eq!(values.get(result), FakeValue::Bool(false));
}

/// Verifies only explicit `call_user_func` string dispatch may inspect its caller variables.
#[test]
fn execute_program_get_defined_vars_rejects_other_dynamic_invocation() {
    let program = parse_fragment(
        br#"function inspect_dynamic_scope() {
    $local = 7;
    $name = "get_defined_vars";
    try {
        $name();
    } catch (Error $error) {
        echo $error->getMessage() . "|";
    }
    try {
        $callback = get_defined_vars(...);
        call_user_func($callback);
    } catch (Error $error) {
        echo $error->getMessage() . "|";
    }
    $visible = call_user_func("get_defined_vars");
    echo $visible["local"];
}
inspect_dynamic_scope();
return true;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "Cannot call get_defined_vars() dynamically|Cannot call get_defined_vars() dynamically|7"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies resource enumeration, PHP ids, type filters, and retained closed entries.
#[test]
fn execute_program_enumerates_live_resources() {
    let program = parse_fragment(
        br#"$first = fopen("php://memory", "w+");
$second = fopen("php://memory", "w+");
$all = get_resources();
echo count($all) . ":";
echo array_key_exists(get_resource_id($first), $all) ? "first:" : "bad:";
echo array_key_exists(get_resource_id($second), $all) ? "second:" : "bad:";
echo count(get_resources("stream")) . ":";
try {
    get_resources("missing");
} catch (ValueError $error) {
    echo $error->getMessage() . ":";
}
fclose($first);
echo count(call_user_func("get_resources")) . ":";
echo count(get_resources("Unknown"));
fclose($second);
return function_exists("get_resources");"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "6:first:second:5:get_resources(): Argument #1 ($type) must be a valid resource type:6:1"
    );
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Verifies the parser's hidden foreach bindings never show up in `get_defined_vars()`.
///
/// `php -n` lists only `a`, `b` and `vars` here.
#[test]
fn execute_program_get_defined_vars_hides_foreach_pattern_bindings() {
    let program = parse_fragment(
        br#"foreach ([[1, 2]] as [$a, $b]) {}
$vars = get_defined_vars();
echo implode(",", array_keys($vars));"#,
    )
    .expect("parse foreach pattern fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("execute foreach pattern fragment");
    assert_eq!(values.output, "a,b");
}

/// Verifies an arrow function leaves a variable the defining scope lacks undefined in its body.
///
/// `php -n` imports only variables that exist, so `get_defined_vars()` in the body is empty.
#[test]
fn execute_program_arrow_function_does_not_capture_a_missing_variable() {
    let program = parse_fragment(
        br#"$present = 1;
$f = fn() => count(get_defined_vars()) . ($present ?? "") . (isset($missing) ? "set" : "unset");
echo $f();"#,
    )
    .expect("parse arrow fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("execute arrow fragment");
    assert_eq!(values.output, "11unset");
}
