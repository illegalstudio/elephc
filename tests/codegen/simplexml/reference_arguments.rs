//! Purpose:
//! Preserves temporary SimpleXML selections passed to reference parameters.
//!
//! Called from:
//! - Managed-libxml2 executable CI through the SimpleXML test module.
//!
//! Key details:
//! - Replacing a reference selection leaves XML intact while mutations through its view stay live.
//! - Native and opaque eval programs check properties, dimensions, casts, escaping and destruction.

use crate::support::*;

/// Native calls create missing paths before subsequent argument side effects.
#[test]
fn test_simplexml_reference_arguments_materialize_missing_paths_bundle() {
    if skip_without_xml_native("test_simplexml_reference_arguments_materialize_missing_paths_bundle") { return; }
    verify_reference_arguments_materialize_missing_paths(false);
}

/// Eval calls preserve the same six lifetime checkpoints within one catalog compile.
#[test]
fn test_simplexml_reference_arguments_materialize_missing_paths_eval_bundle() {
    if skip_without_xml_native("test_simplexml_reference_arguments_materialize_missing_paths_eval_bundle") { return; }
    verify_reference_arguments_materialize_missing_paths(true);
}

/// Keeps every source case, argv checkpoint, expected value and strict heap assertion in both modes.
fn verify_reference_arguments_materialize_missing_paths(eval_mode: bool) {
    let body = r#"
function replaceMissingXmlSelection(&$value, string $observed): void {
    echo get_class($value), ':', $observed, '|'; $value = 'replacement';
}
function observeMissingXmlSelection(SimpleXMLElement $xml): string {
    return isset($xml->nested->child) ? 'created' : 'absent';
}
$xml = new SimpleXMLElement('<r><p>old</p><q>4</q></r>');
replaceMissingXmlSelection($xml->missing, 'first');
replaceMissingXmlSelection($xml->nested->child, observeMissingXmlSelection($xml));
$name = 'dynamic'; replaceMissingXmlSelection($xml->{$name}, 'name');
echo (int)isset($xml->missing), ':', (int)isset($xml->nested->child), ':', (int)isset($xml->dynamic), '|';
echo (string)$xml->missing, ':', (string)$xml->nested->child, ':', (string)$xml->dynamic, '|';
echo (int)settype($xml->q, 'integer'), ':', (string)$xml->q, '|';
class MissingXmlSelectionConsumer {
    public function __construct(&$value) { $value = 'ctor'; }
    public function change(&$value): void { $value = 'method'; }
    public static function changeStatic(&$value): void { $value = 'static'; }
    public function __invoke(&$value): void { $value = 'invoke'; }
}
$consumer = new MissingXmlSelectionConsumer($xml->ctor);
$consumer->change($xml->method);
MissingXmlSelectionConsumer::changeStatic($xml->stat);
$consumer($xml->invoke);
$callback = $consumer->change(...); $callback($xml->bound);
$callback = MissingXmlSelectionConsumer::changeStatic(...); $callback($xml->boundStatic);
$callback = function (&$value): void { $value = 'closure'; }; $callback($xml->closure);
echo (int)isset($xml->ctor), (int)isset($xml->method), (int)isset($xml->stat), (int)isset($xml->invoke),
    (int)isset($xml->bound), (int)isset($xml->boundStatic), (int)isset($xml->closure), '|';
function readMissingXmlSelection($value): void { echo get_class($value), '|'; }
readMissingXmlSelection($xml->unread); echo (int)isset($xml->unread), '|';
function replaceMissingVariadicXmlSelection(&...$values): void {
    if (array_key_exists('slot', $values)) { $values['slot'] = 'replacement'; }
    else { $values[0] = 'replacement'; }
}
replaceMissingVariadicXmlSelection($xml->tail);
replaceMissingVariadicXmlSelection($xml->tail[0]);
$callback = replaceMissingVariadicXmlSelection(...); $callback(slot: $xml->namedTail);
echo (int)isset($xml->tail), (int)isset($xml->namedTail), '|';
function replaceOneMissingXmlSelection(&$value): void { $value = 'replacement'; }
$dimensionCallback = replaceOneMissingXmlSelection(...);
$dimensionCallback($xml->positionalDimension[0]);
$dimensionCallback(value: $xml->namedDimension[0]);
echo (int)isset($xml->positionalDimension), (int)isset($xml->namedDimension), '|';
function runtimeMissingXmlReference(&$value, string $after): void { echo $after, '|'; $value = 'replacement'; }
function runtimeMissingXmlValue($value, string $after): void { echo $after, '|'; }
function runtimeMissingXmlCall(mixed $callback, SimpleXMLElement $root): void {
    $callback($root->runtime, isset($root->runtime) ? 'created' : 'absent');
    $callback(value: $root->runtimeNamed[0], after: isset($root->runtimeNamed) ? 'created' : 'absent');
    $name = 'runtimeDynamic';
    $callback($root->{$name}, isset($root->{$name}) ? 'created' : 'absent');
    echo (int)isset($root->runtime), (int)isset($root->runtimeNamed), (int)isset($root->{$name}), '|';
}
runtimeMissingXmlCall(runtimeMissingXmlReference(...), new SimpleXMLElement('<r/>'));
runtimeMissingXmlCall(runtimeMissingXmlValue(...), new SimpleXMLElement('<r/>'));
function runtimeMissingXmlAfterEval(mixed $callback, SimpleXMLElement $root, string $source): void {
    eval($source);
    $callback($root->afterEval, isset($root->afterEval) ? 'created' : 'absent');
    $callback(value: $root->afterEvalNamed[0], after: isset($root->afterEvalNamed) ? 'created' : 'absent');
    echo (int)isset($root->afterEval), (int)isset($root->afterEvalNamed), '|';
}
$barrier = $argc > 0 ? '' : 'echo "unexpected";';
runtimeMissingXmlAfterEval(runtimeMissingXmlReference(...), new SimpleXMLElement('<r/>'), $barrier);
runtimeMissingXmlAfterEval(runtimeMissingXmlValue(...), new SimpleXMLElement('<r/>'), $barrier);
"#;
    let expected = "SimpleXMLElement:first|SimpleXMLElement:created|SimpleXMLElement:name|1:1:1|::|1:4|1111111|SimpleXMLElement|0|11|11|created|created|created|111|absent|absent|absent|000|created|created|11|absent|absent|00|";
    let mut body = body.to_string();
    for (argc, marker) in [
        (2, "replaceMissingVariadicXmlSelection($xml->tail);"),
        (3, "replaceMissingVariadicXmlSelection($xml->tail[0]);"),
        (4, "$callback = replaceMissingVariadicXmlSelection(...);"),
        (5, "echo (int)isset($xml->tail), (int)isset($xml->namedTail), '|';"),
        (6, "runtimeMissingXmlCall(runtimeMissingXmlReference(...), new SimpleXMLElement('<r/>'));"),
    ] {
        assert_eq!(body.matches(marker).count(), 1, "{marker}");
        body = body.replace(marker, &format!("if ($argc === {argc}) {{ return; }}\n{marker}"));
    }
    let native = format!("<?php {body}");
    let encoded = body.replace('\\', "\\\\").replace('\'', "\\'");
    let eval = format!("<?php $xmlCapability = new SimpleXMLElement('<r/>'); unset($xmlCapability); $code = $argc > 0 ? '{encoded}' : ''; eval($code); unset($code);");
    let before_variadic = expected.split_inclusive('|').take(9).collect::<String>();
    let before_runtime = expected.split_inclusive('|').take(11).collect::<String>();
    let expected_windows = [expected, &before_variadic, &before_variadic, &before_variadic, &before_variadic, &before_runtime];
    let arguments = ["checkpoint"; 5];
    let argv = (0..=5).map(|length| &arguments[..length]).collect::<Vec<_>>();
    let mode = usize::from(eval_mode);
    let source = if eval_mode { &eval } else { &native };
    let (runs, assembly) = compile_and_run_with_heap_debug_and_asm_per_argv(source, &argv);
    preserve_stdout_mismatches(source, &assembly, &runs, &expected_windows);
    let mut failures = Vec::new();
    for (window, (out, expected)) in runs.iter().zip(expected_windows).enumerate() {
        if !out.success || out.stdout != expected || !out.stderr.contains("HEAP DEBUG: leak summary: clean") {
            failures.push(format!("mode={mode} window={window}: stdout={} stderr={}", out.stdout, out.stderr));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Native indirect calls inspect eval closure modes in the closure's owning context.
#[test]
fn test_simplexml_foreign_context_reference_arguments_bundle() {
    if skip_without_xml_native("test_simplexml_foreign_context_reference_arguments_bundle") { return; }
    let source = r#"<?php
function invokeForeignXmlReference(mixed $callback, SimpleXMLElement $root): void {
    $callback($root->missing);
    echo (int)isset($root->missing), '|';
}
$code = $argc > 0 ? '
$foreignReference = function (&$value): void { $value = "ref"; };
$foreignValue = function ($value): void {};
' : '';
eval($code);
invokeForeignXmlReference($foreignReference, new SimpleXMLElement('<r/>'));
invokeForeignXmlReference($foreignValue, new SimpleXMLElement('<r/>'));
unset($foreignReference, $foreignValue, $code);
"#;
    let (output, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&output), &["1|0|"]);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "1|0|");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    assert!(!output.stderr.contains("Warning:"), "{}", output.stderr);
}

/// Reference arguments keep selected views without replaying a parent property store.
///
/// The native and opaque-eval programs each compile on their own, so the caller picks one.
fn assert_reference_argument_selections(opaque_eval: bool) {
    if skip_without_xml_native("test_simplexml_reference_argument_selections_bundle") { return; }
    let body = r#"
class ReferenceSelectionXml extends SimpleXMLElement {}
function replaceReferenceSelection(&$value): void { $value = "new"; }
function escapeReferenceSelection(&$value): callable {
    return function (bool $replace) use (&$value): mixed {
        if ($replace) { $value = "detached"; }
        return $value;
    };
}
function touchReferenceSelection(&$value): void { $value["id"] = "kept"; }
function throwReferenceSelection(&$value): void { $value = "throw"; throw new RuntimeException("stop"); }
function referenceSelectionWarning(int $severity, string $message): bool {
    if (!str_contains($message, 'must be passed by reference')) { throw new RuntimeException($message); }
    return true;
}
function exerciseReferenceSelection(SimpleXMLElement $root): void {
    replaceReferenceSelection($root->p); echo (string)$root->p, "|";
    $references = escapeReferenceSelection($root->p);
    $root->p = "changed"; echo (string)$references(false), "|";
    $references(true); echo (string)$root->p, "|";
    replaceReferenceSelection($root->p[0]); echo (string)$root->p, "|";
    replaceReferenceSelection($root->a->b); echo (string)$root->a->b, "|";
    $name = "p"; replaceReferenceSelection($root->{$name}); echo (string)$root->p, "|";
    echo (int)settype($root->q, "integer"), ":", (string)$root->q, "|";
    echo (int)settype(type: "integer", var: $root->a->b), ":", (string)$root->a->b, "|";
    touchReferenceSelection($root->p); echo (string)$root->p["id"], "|";
    try { throwReferenceSelection($root->p); }
    catch (RuntimeException $error) { echo $error->getMessage(), ":", (string)$root->p, "|"; unset($error); }
    set_error_handler(referenceSelectionWarning(...));
    call_user_func('replaceReferenceSelection', $root->readOnlyCall);
    call_user_func_array('replaceReferenceSelection', [$root->readOnlyArray]);
    restore_error_handler();
    echo (int)isset($root->readOnlyCall), ':', (int)isset($root->readOnlyArray), '|';
    unset($references);
}
$base = new SimpleXMLElement("<r><p>old</p><q>4</q><a><b>8</b></a></r>");
exerciseReferenceSelection($base); unset($base);
$subclass = new ReferenceSelectionXml("<r><p>old</p><q>4</q><a><b>8</b></a></r>");
exerciseReferenceSelection($subclass); unset($subclass);
class ReferenceSelectionDestructorXml extends SimpleXMLElement {
    public function __destruct() { echo "drop:", $this->getName(), "|"; }
}
function makeReferenceSelection(): ReferenceSelectionDestructorXml {
    return new ReferenceSelectionDestructorXml("<r><p>old</p></r>");
}
function consumeReferenceSelection(&$value): void { echo "call|"; $value = "new"; echo "tail|"; }
consumeReferenceSelection(makeReferenceSelection()->p);
$keptReferenceRoot = new ReferenceSelectionDestructorXml('<r/>');
consumeReferenceSelection($keptReferenceRoot->p);
echo 'after|'; unset($keptReferenceRoot); echo 'end|';
$keptReferenceRoot = new ReferenceSelectionDestructorXml('<r/>');
consumeReferenceSelection($keptReferenceRoot->a->b);
echo 'after|'; unset($keptReferenceRoot); echo 'end|';
$keptReferenceRoot = new ReferenceSelectionDestructorXml('<r/>');
$referenceName = 'p'; consumeReferenceSelection($keptReferenceRoot->{$referenceName});
echo 'after|'; unset($keptReferenceRoot); echo 'end|';
"#;
    let native = format!("<?php {body}");
    let encoded = body.replace('\\', "\\\\").replace('\'', "\\'");
    let eval = format!("<?php $capability = new SimpleXMLElement('<r/>'); unset($capability); $source = $argc > 0 ? '{encoded}' : ''; eval($source); unset($source);");
    let row = "old|changed|changed|changed|8|changed|1:4|1:8|kept|stop:changed|0:0|";
    let expected = row.repeat(2) + "drop:r|call|drop:p|tail|call|drop:p|tail|after|drop:r|end|call|drop:b|tail|after|drop:r|drop:a|end|call|drop:p|tail|after|drop:r|end|";
    let (mode, source) = if opaque_eval { ("eval", &eval) } else { ("native", &native) };
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&out), &[&expected]);
    assert!(out.success, "mode={mode}: stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "mode={mode}");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "mode={mode}: {}", out.stderr);
    assert!(!out.stderr.contains("Warning:"), "mode={mode}: {}", out.stderr);
}

/// The native program keeps selected reference-argument views.
#[test]
fn test_simplexml_reference_argument_selections_bundle() {
    assert_reference_argument_selections(false);
}

/// The opaque-eval program keeps selected reference-argument views.
#[test]
fn test_simplexml_reference_argument_selections_eval_bundle() {
    assert_reference_argument_selections(true);
}

/// Binding a reference to a SimpleXML property seeds an independent cell with the child view.
///
/// PHP auto-vivifies the selected child, then writes through the reference cell only: the XML
/// tree keeps the original value. An ordinary object keeps its shared property cell, so the
/// XML selection path must not take it over.
#[test]
fn test_simplexml_property_reference_binding_bundle() {
    if skip_without_xml_native("test_simplexml_property_reference_binding_bundle") { return; }
    let source = r#"<?php
class PropertyReferencePlain { public int $value = 1; }
$xml = new SimpleXMLElement('<r><a>old</a></r>');
$reference =& $xml->a;
echo get_class($reference), ':', (string)$reference, '|';
echo $xml->asXML(), '|';
$missing = new SimpleXMLElement('<a/>');
$absent =& $missing->a;
echo $missing->asXML(), '|';
$plain = new PropertyReferencePlain();
$shared =& $plain->value;
$shared = 5;
echo $plain->value, '|';
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let expected = "SimpleXMLElement:old|<?xml version=\"1.0\"?>\n<r><a>old</a></r>\n|<?xml version=\"1.0\"?>\n<a><a/></a>\n|5|";
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}


/// Every callable form (closures, first-class callables, bound methods, names, arrays, invokable
/// objects, builtins, variadics, named arguments, `__call` trampolines), by value and by
/// reference, over array elements, properties and SimpleXML selections prints what `php -n`
/// prints, leaks nothing, and -- the program being a build without the interpreter -- answers the passing-mode
/// query from the callable's own descriptor instead of linking the interpreter.
#[test]
fn test_callable_parameter_query_answers_every_callable_form_natively() {
    if skip_without_xml_native("test_callable_parameter_query_answers_every_callable_form_natively") { return; }
    let source = include_str!("../../fixtures/callable_by_ref_forms.php");
    let path = std::env::temp_dir().join(format!("elephc_by_ref_forms_{}.php", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let php = std::process::Command::new("php").arg("-n").arg(&path).output().expect("php -n reference");
    let _ = std::fs::remove_file(&path);
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, String::from_utf8_lossy(&php.stdout));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!asm.contains("__elephc_eval_callable_parameter_is_by_ref"), "the query must not reach the bridge");
    assert!(asm.contains("__rt_callable_param_is_by_ref"), "the shared native routine answers it");
}

/// The Symfony Demo's passing-mode query shapes (an unknown callable handed an array element or a
/// property, SimpleXMLElement in the program, compiler `usort`/`uasort` helpers) compile as a
/// build without the interpreter, which never silently falls back to the interpreter: the harness compiles closed
/// first and links the interpreter only on need, so a bridge symbol in the assembly means the
/// fallback happened. Output matches `php -n` and the heap stays clean.
#[test]
fn test_no_interpreter_demo_query_shapes_link_no_interpreter() {
    if skip_without_xml_native("test_no_interpreter_demo_query_shapes_link_no_interpreter") { return; }
    let source = include_str!("../../fixtures/no_interpreter_by_ref_demo_shapes.php");
    let path = std::env::temp_dir().join(format!("elephc_by_ref_demo_{}.php", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let php = std::process::Command::new("php").arg("-n").arg(&path).output().expect("php -n reference");
    let _ = std::fs::remove_file(&path);
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, String::from_utf8_lossy(&php.stdout));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    for forbidden in ["__elephc_eval_callable_parameter_is_by_ref", "__elephc_eval_execute", "elephc_magician"] {
        assert!(!asm.contains(forbidden), "no-interpreter assembly mentions {forbidden}");
    }
}

/// An unknown callable called with an erased element or property argument inside loops, while
/// SimpleXMLElement is in the program: scalar, string, array, object and null elements, nested
/// dimensions, property receivers, ArrayAccess and SimpleXML receivers, by-value and by-reference
/// callees and a throwing callee. Each execution of a call site starts from a fresh selection
/// cell (a retired cell used to be reused: free-list corruption, or a leaked cell).
#[test]
fn test_descriptor_element_arguments_in_loops_match_php_with_a_clean_heap() {
    if skip_without_xml_native("test_descriptor_element_arguments_in_loops_match_php_with_a_clean_heap") { return; }
    let source = include_str!("../../fixtures/descriptor_element_arguments_in_loops.php");
    let path = std::env::temp_dir().join(format!("elephc_elem_loops_{}.php", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let php = std::process::Command::new("php").arg("-n").arg(&path).output().expect("php -n reference");
    let _ = std::fs::remove_file(&path);
    let (out, _asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, String::from_utf8_lossy(&php.stdout));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference callee reached through a callable resolved only at run time writes through the
/// array elements (nested, missing keys vivified, typed lists), properties (typed, dynamic,
/// static), named and variadic arguments it was handed, and a readonly property or an
/// ArrayAccess object is refused/notified like php. No SimpleXMLElement is in the program, and
/// the program is a build without the interpreter.
#[test]
fn test_by_ref_write_back_through_callables_matches_php_with_a_clean_heap() {
    let source = include_str!("../../fixtures/by_ref_write_back_through_callables.php");
    let path = std::env::temp_dir().join(format!("elephc_write_back_{}.php", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let php = std::process::Command::new("php").arg("-n").arg(&path).output().expect("php -n reference");
    let _ = std::fs::remove_file(&path);
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected_without_notice(&php.stdout));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    for forbidden in ["__elephc_eval_callable_parameter_is_by_ref", "__elephc_eval_execute", "elephc_magician"] {
        assert!(!asm.contains(forbidden), "no-interpreter assembly mentions {forbidden}");
    }
}

/// Places (typed list and hash locals, nested lists, a call-computed key, properties) handed to a
/// run-time callable whose callee takes them by value read exactly as ordinary arguments, with the
/// local's storage normalized once before the passing mode splits the control flow.
#[test]
fn test_places_through_by_value_callables_read_like_php_with_a_clean_heap() {
    let source = include_str!("../../fixtures/by_ref_places_through_by_value_callables.php");
    let path = std::env::temp_dir().join(format!("elephc_by_value_places_{}.php", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let php = std::process::Command::new("php").arg("-n").arg(&path).output().expect("php -n reference");
    let _ = std::fs::remove_file(&path);
    let (out, _asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, String::from_utf8_lossy(&php.stdout));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Inside an integer loop (`$i`, `$s` kept unboxed around a place argument), a callee that takes the
/// element by reference still writes it back, a by-value callee reads it, a loop alternating both
/// modes does each, and an accumulator that overflows into a float still matches php.
#[test]
fn test_by_reference_place_argument_writes_back_inside_an_integer_loop() {
    let source = include_str!("../../fixtures/by_ref_place_loop_write_back.php");
    let path = std::env::temp_dir().join(format!("elephc_place_loop_{}.php", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let php = std::process::Command::new("php").arg("-n").arg(&path).output().expect("php -n reference");
    let _ = std::fs::remove_file(&path);
    let (out, _asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, String::from_utf8_lossy(&php.stdout));
    assert!(out.stdout.starts_with("9 [1,2,3] 3\n60 [10,20,30] 3\n106 [1,102,3] 3\n"), "{}", out.stdout);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An element of an untyped static property list (inferred as an int list) bound by a run-time
/// callable keeps whatever the callee writes, as php does (`php -n`: `[1,7]`, `[1,"W"]`,
/// `[1,1.5]`, `[1,[3]]`, `[1,9]`): the property's storage is widened because a run-time callee may
/// write any type, instead of raising a TypeError or coercing the value. A declared `array`
/// property behaves the same.
#[test]
fn test_untyped_static_list_element_through_a_callable_stores_what_the_callee_writes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box { public static $st = [1, 2]; public static array $declared = [1, 2]; }
function through(callable $f, mixed $x) {
    try { $f(Box::$st[1], $x); echo json_encode(Box::$st), "\n"; }
    catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
function throughDeclared(callable $f, mixed $x) {
    try { $f(Box::$declared[0], $x); echo json_encode(Box::$declared), "\n"; }
    catch (TypeError $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
$set = function (&$v, $x) { $v = $x; };
through($set, 7);
through($set, 'W');
through($set, 1.5);
through($set, [3]);
through($set, 9);
throughDeclared($set, 'D');
throughDeclared($set, 2.5);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout,
        "[1,7]\n[1,\"W\"]\n[1,1.5]\n[1,[3]]\n[1,9]\n[\"D\",2]\n[2.5,2]\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// elephc-164j: a property named at run time on a class whose properties are all typed `int`
/// reads as `int`, and the owned cell the name ladder produced was never retired (two boxes leaked
/// per bound argument; one untyped property made the read `mixed` and hid it).
#[test]
fn test_dynamic_property_of_an_all_int_class_bound_through_a_callable_leaks_nothing() {
    let out = compile_and_run_with_heap_debug(r#"<?php
final class Frozen { public function __construct(public readonly int $fixed = 4, public int $free = 5) {} }
function viaDynamic(callable $bump, string $name) { $f = new Frozen; $bump($f->$name); echo $f->$name, "\n"; }
function peek(string $name) { $f = new Frozen; echo $f->$name + 1, "\n"; var_dump($f->$name); }
$write = static function (&$v) { $v = 9; };
$read = static function ($v) { echo "by value ", $v, "\n"; };
viaDynamic($write, "free");
viaDynamic($read, "free");
viaDynamic($read, "fixed");
peek("free");
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "9\nby value 5\n5\nby value 4\n4\n6\nint(5)\n", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// php prints its Notice on stdout; elephc prints diagnostics on stderr, so the reference drops it.
fn expected_without_notice(php_stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(php_stdout).into_owned();
    let mut kept = String::new();
    let mut skip = false;
    for line in text.split_inclusive('\n') {
        if line == "\n" { skip = true; continue; }
        if skip && line.starts_with("Notice: ") { skip = false; continue; }
        if skip { kept.push('\n'); skip = false; }
        kept.push_str(line);
    }
    kept
}

/// The size contract of the passing-mode query: one call of the shared routine per place argument
/// of a run-time callable, none for plain values, a known callee, `call_user_func` or an array
/// builtin, and the routine's body is emitted once however many sites there are.
#[test]
fn test_passing_mode_query_costs_one_shared_call_per_place_argument() {
    let source = r#"<?php
class Box { public $p = 1; public static $s = 2; public $items = [1]; }
function known(&$v) { $v = 1; }
function placeArguments(callable $cb, array $a, Box $o) {
    $cb($a['k']);
    $cb($o->p);
    $cb(Box::$s);
    $cb($o->items[0], $a[1]);
}
function noPlaceArguments(callable $cb, array $a, Box $o) {
    $x = 1;
    $cb($x);
    $cb(1 + 2, 'lit', $a);
    call_user_func($cb, $a['k'], $o->p);
    usort($a, fn ($l, $r) => $l <=> $r);
    array_map($cb, $a);
}
function knownCallee(array $a, Box $o) { known($a[0]); known($o->p); }
placeArguments(fn ($v) => $v, ['k' => 1, 1 => 2], new Box);
noPlaceArguments(fn ($v) => $v, [3, 1], new Box);
knownCallee([1], new Box);
echo "done\n";
"#;
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "done\n");
    let call = if cfg!(target_arch = "x86_64") { "call __rt_callable_param_is_by_ref" } else { "bl __rt_callable_param_is_by_ref" };
    let calls = asm.matches(call).count() + asm.matches(&call.replace("__rt", "___rt")).count();
    assert_eq!(calls, 5, "one shared call per place argument of an unknown callable, none elsewhere");
}
