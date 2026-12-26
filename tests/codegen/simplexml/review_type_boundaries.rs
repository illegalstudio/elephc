//! Purpose:
//! Preserves shared native arithmetic and non-null object boundaries for XML selections.
//!
//! Called from:
//! - The SimpleXML codegen CI suite with managed libxml2.
//!
//! Key details:
//! - AOT and opaque eval use independent declarations in one heap-checked bundle.
//! - Expected TypeError text excludes only the PHP oracle's variable callsite paths.

use crate::support::*;

/// Opaque receivers select collectors without changing eval overrides or reference arguments.
#[test]
fn test_simplexml_selected_variadic_method_signature_after_eval_bundle() {
    if skip_without_xml_native("test_simplexml_selected_variadic_method_signature_after_eval_bundle") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
class SourceVariadicXml extends SimpleXMLElement {
    public function collect(self ...$nodes): void { echo 'collect:', count($nodes), '|'; }
    public function prefix(int $first, self ...$nodes): void { echo $first, ':', count($nodes), '|'; }
    public function change(mixed &...$values): void { $values[0] += 1; }
}
class SourceVariadicInherited extends SourceVariadicXml {}
function sourceVariadicMake(): mixed { return new SourceVariadicInherited('<r/>'); }
function sourceVariadicNullable(bool $present): ?SourceVariadicXml {
    return $present ? new SourceVariadicXml('<r/>') : null;
}
function sourceVariadicArgument(): SourceVariadicXml {
    echo 'unexpected|'; return new SourceVariadicXml('<r/>');
}
function sourceVariadicNullsafe(?SourceVariadicXml $node): void {
    $node?->collect(sourceVariadicArgument());
}
$node = sourceVariadicMake();
$present = $node;
$code = $argc > 0 ? '
class EvalVariadicOverride extends SourceVariadicXml {
    public function collect(?SourceVariadicXml ...$nodes): void { echo "eval-child:", count($nodes), "|"; }
}
class EvalVariadicFixed {
    public function collect(int $first, int $second = 2): void { echo "eval-fixed:", $first + $second, "|"; }
}
$evalChild = new EvalVariadicOverride("<r/>"); $other = new EvalVariadicFixed();
' : '';
eval($code);
$missing = $node->missing->child;
try { $node->collect($missing); }
catch (TypeError $error) { echo explode(', called in ', $error->getMessage())[0], '|'; }
$node->collect($present);
$node->collect();
$node->collect($present, $present);
$node->collect(first: $present, second: $present);
$node->collect(...[$present, $present]);
$node->prefix(7, $present, $present);
try { $node->prefix(); } catch (ArgumentCountError $error) {
    echo str_contains($error->getMessage(), 'exactly 1 expected') ? 'arity|' : 'wrong-arity|';
}
$number = 1; $node->change($number); echo $number, '|';
$evalChild->collect($missing);
$other->collect(1);
sourceVariadicNullsafe(sourceVariadicNullable($argc < 0));
echo 'done';
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "SourceVariadicXml::collect(): Argument #1 must be of type SourceVariadicXml, null given|collect:1|collect:0|collect:2|collect:2|collect:2|7:2|arity|2|eval-child:1|eval-fixed:3|done");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
}

/// A variadic guard fails before the body collects its arguments for `func_get_args()`: the trace
/// then lists the declared variadic parameter instead of reading the missing collector.
#[test]
fn test_simplexml_variadic_guard_trace_precedes_argument_collection() {
    if skip_without_xml_native("test_simplexml_variadic_guard_trace_precedes_argument_collection") { return; }
    let out = compile_and_run_capture(r#"<?php
class TraceCollector {
    public function counted(int $a = 1, SimpleXMLElement ...$nodes): void { echo func_num_args(), '|'; }
    public function listed(SimpleXMLElement ...$nodes): void { echo count(func_get_args()), '|'; }
}
$root = new SimpleXMLElement('<r/>');
$missing = $root->missing->child;
$box = new TraceCollector();
$box->counted(1, $root); $box->listed($root, $root);
foreach ([0, 1, 2] as $case) {
    try {
        if ($case === 0) { $box->counted(1, $root, $missing); }
        elseif ($case === 1) { $box->listed($missing); }
        else { $box->listed($root, $missing); }
    } catch (TypeError $error) { echo str_replace(__FILE__, 'F', $error->getTraceAsString()), "\n"; }
}
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "2|2|#0 F(12): TraceCollector->counted(1, Object(SimpleXMLElement), NULL)\n#1 {main}\n\
        #0 F(13): TraceCollector->listed(NULL)\n#1 {main}\n\
        #0 F(14): TraceCollector->listed(Object(SimpleXMLElement), NULL)\n#1 {main}\n");
}

/// Caller-side nullable guards retain closure and first-class function diagnostic names.
#[test]
fn test_simplexml_callable_argument_guards_keep_source_labels() {
    if skip_without_xml_native("test_simplexml_callable_argument_guards_keep_source_labels") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
function callableLabelMaybe(bool $present): mixed {
    return $present ? new SimpleXMLElement('<r/>') : null;
}
function callableLabelFunction(SimpleXMLElement $node): void { echo 'unexpected|'; }
function callableLabelArguments(mixed $node): array { return [$node]; }
function callableLabelReport(TypeError $error): void {
    $message = explode(', called in ', $error->getMessage())[0];
    echo str_starts_with($message, '{closure:') ? 'closure|' : 'function|';
    echo substr($message, strpos($message, 'Argument #')), '|';
}
$missing = callableLabelMaybe($argc < 0);
$plain = function(SimpleXMLElement $node): void { echo 'unexpected|'; };
$generator = function(SimpleXMLElement $node): Generator { yield 1; };
$function = callableLabelFunction(...);
$arguments = callableLabelArguments($missing);
try { call_user_func_array($plain, $arguments); } catch (TypeError $error) { callableLabelReport($error); }
try { call_user_func_array($generator, $arguments); } catch (TypeError $error) { callableLabelReport($error); }
try { call_user_func_array($function, $arguments); } catch (TypeError $error) { callableLabelReport($error); }
foreach ($generator(new SimpleXMLElement('<r/>')) as $number) { echo $number; }
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let argument = "Argument #1 ($node) must be of type SimpleXMLElement, null given|";
    assert_eq!(out.stdout, format!("closure|{argument}closure|{argument}function|{argument}1"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

const ARITHMETIC: &str = include_str!("../../fixtures/simplexml/iterator_arithmetic.php");
const ARITHMETIC_EVAL: &str = include_str!("../../fixtures/simplexml/iterator_arithmetic_eval.php");
const BOUNDARIES: &str = include_str!("../../fixtures/simplexml/typed_object_boundaries.php");
const REFERENCES: &str = include_str!("../../fixtures/simplexml/reference_object_boundaries.php");
const GENERATORS: &str = include_str!("../../fixtures/simplexml/generator_object_boundaries.php");
// Both users of this fixture also run `eval()`, which boxes by-reference returns: the `finally`
// that nulls the returned local then prints nothing, as in PHP.
const REFERENCES_EXPECTED: &str = "referenceReturnBoundaryXml(): Return value must be of type SimpleXMLElement, null returned\nthrowingFinallyReferenceBoundaryXml(): Return value must be of type SimpleXMLElement, null returned\npresent\nchanged\nalias\n";
const GENERATORS_EXPECTED: &str = "generatorBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nvariadicGeneratorBoundaryXml(): Argument #2 must be of type SimpleXMLElement, null given\niterableGeneratorBoundaryXml(): Argument #1 ($nodes) must be of type Traversable|array, null given\nBoundaryXmlGeneratorMethods::generate(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nBoundaryXmlGeneratorElement::relativeGenerator(): Argument #1 ($node) must be of type BoundaryXmlGeneratorElement, null given\nArgument #1 ($node) must be of type SimpleXMLElement, null given\n1\ngenerator_created|generator_body|1|generator_done\n";
const ARITHMETIC_EXPECTED: &str = "int(5)\nint(6)\nint(-1)\nfloat(1.5)\nint(1)\nint(9)\nint(7)\nint(7)\nint(7)\nint(-2)\nint(-5)\nint(3)\nint(6)\n";
const ARITHMETIC_EVAL_EXPECTED: &str = "int(5)\nint(6)\nint(-1)\nfloat(1.5)\nint(1)\nint(9)\nint(7)\nint(7)\nint(7)\nint(-2)\nint(-5)\n";
const BOUNDARIES_EXPECTED: &str = "acceptBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nacceptSpecificBoundaryXml(): Argument #1 ($node) must be of type BoundaryXmlElement, null given\nacceptObjectBoundaryXml(): Argument #1 ($node) must be of type object, null given\nacceptPeerBoundaryXml(): Argument #1 ($node) must be of type BoundaryXmlPeer, null given\nacceptUnionBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement|SimpleXMLIterator, null given\nacceptBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nacceptBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nacceptRefBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nacceptIterableBoundaryXml(): Argument #1 ($nodes) must be of type Traversable|array, null given\nvariadicBoundaryXml(): Argument #3 must be of type SimpleXMLElement, null given\nvariadicBoundaryXml(): Argument #3 must be of type SimpleXMLElement, null given\nvariadicBoundaryXml(): Argument #2 must be of type SimpleXMLElement, null given\nreferenceVariadicBoundaryXml(): Argument #1 must be of type SimpleXMLElement, null given\norderedVariadicBoundaryXml(): Argument #1 ($first) must be of type SimpleXMLElement, null given\norderedVariadicBoundaryXml(): Argument #1 ($first) must be of type SimpleXMLElement, null given\norderedVariadicBoundaryXml(): Argument #1 ($first) must be of type SimpleXMLElement, null given\nreturnBoundaryXml(): Return value must be of type SimpleXMLElement, null returned\nreturnUnionBoundaryXml(): Return value must be of type SimpleXMLElement|SimpleXMLIterator, null returned\nreturnIterableBoundaryXml(): Return value must be of type Traversable|array, null returned\naliasedReturnBoundaryXml(): Return value must be of type SimpleXMLElement, null returned\nCannot assign null to property BoundaryXmlBox::$node of type SimpleXMLElement\nCannot assign null to property BoundaryXmlBox::$node of type SimpleXMLElement\nCannot assign null to property BoundaryXmlBox::$node of type SimpleXMLElement\nCannot assign null to property BoundaryXmlBox::$node of type SimpleXMLElement\npresent\nCannot assign null to property BoundaryXmlBox::$union of type SimpleXMLElement|int\nint(1)\nCannot assign null to property BoundaryXmlBox::$items of type Traversable|array\nCannot assign null to property BoundaryXmlBox::$staticItems of type Traversable|array\nNULL\nCannot assign null to property BoundaryXmlBox::$staticNode of type SimpleXMLElement\npresent\nCannot assign null to property BoundaryXmlStaticChild::$node of type SimpleXMLElement\npresent\n1:Cannot assign null to property BoundaryXmlBox::$staticNode of type SimpleXMLElement\n1:Cannot assign null to property BoundaryXmlBox::$staticNode of type SimpleXMLElement\nBoundaryXmlReturnBase::missingStatic(): Return value must be of type BoundaryXmlReturnChild, null returned\nBoundaryXmlReturnBase::missingSelf(): Return value must be of type BoundaryXmlReturnBase, null returned\nBoundaryXmlReturnBase::missingStaticCall(): Return value must be of type BoundaryXmlReturnChild, null returned\nBoundaryXmlConstructor::__construct(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nBoundaryXmlMethods::__propset_node(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nBoundaryXmlMethods::__propget_node(): Return value must be of type SimpleXMLElement, null returned\nBoundaryXmlMethods::accept(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nBoundaryXmlMethods::acceptStatic(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nBoundaryXmlElement::relativeVariadic(): Argument #1 must be of type BoundaryXmlElement, null given\nacceptBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nacceptBoundaryXml(): Argument #1 ($node) must be of type SimpleXMLElement, null given\nArgument #1 ($node) must be of type SimpleXMLElement, null given\nBoundaryXmlHook::$node::set(): Argument #1 ($value) must be of type SimpleXMLElement, null given\nNULL\nNULL\npresent\nentered|reference|peer|nullable|iterable|variadic|reference_variadic|done\n";

/// Makes the renamed fixture reach Magician with runtime-unknown source, without extra compiles.
fn opaque_fixture(source: &str) -> String {
    let body = source.strip_prefix("<?php").unwrap().replace('\\', "\\\\").replace('\'', "\\'");
    format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);")
}

/// A return in one switch case cannot make its sibling read a raw nullable slot as an object cell.
#[test]
fn test_simplexml_reference_return_switch_siblings_keep_nullable_storage() {
    if skip_without_xml_native("test_simplexml_reference_return_switch_siblings_keep_nullable_storage") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
function &switchReferenceBoundaryXml(SimpleXMLElement $root, int $choice): SimpleXMLElement {
    $node = $root->present;
    switch ($choice) {
        case 1: return $node;
        default:
            $node = $root->missing->child;
            var_dump($node);
            $node = $root->changed;
            return $node;
    }
}
$root = new SimpleXMLElement('<r><present>ok</present><changed>later</changed></r>');
$first =& switchReferenceBoundaryXml($root, $argc > 0 ? 1 : 0);
echo $first->getName(), '|';
$second =& switchReferenceBoundaryXml($root, $argc > 0 ? 2 : 0);
echo $second->getName(), '|';
$second['id'] = 'alias'; echo (string)$root->changed['id'];
unset($first, $second, $root);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "present|NULL\nchanged|alias");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Both native class lineages and nullable reads preserve PHP results and strict heap cleanup.
#[test]
fn test_simplexml_review_type_boundaries_bundle() {
    if skip_without_xml_native("test_simplexml_review_type_boundaries_bundle") { return; }
    // Prefix incdec is intentionally covered only by compiled PHP until Magician supports that
    // syntax. The eval fixture retains every supported arithmetic and compound-update boundary.
    let arithmetic_eval = opaque_fixture(ARITHMETIC_EVAL);
    let boundaries_eval = opaque_fixture(&BOUNDARIES.replace("BoundaryXml", "EvalBoundaryXml"));
    let boundaries_eval_expected = BOUNDARIES_EXPECTED.replace("BoundaryXml", "EvalBoundaryXml");
    // Magician rejects reference-return declarations and yield; compiled PHP covers both.
    let boundaries_aot = format!("{BOUNDARIES}\n{}\n{}",
        REFERENCES.strip_prefix("<?php").unwrap(), GENERATORS.strip_prefix("<?php").unwrap());
    let boundaries_aot_expected = format!("{BOUNDARIES_EXPECTED}{REFERENCES_EXPECTED}{GENERATORS_EXPECTED}");
    assert_bundle_with(&[
        BundleCase { name: "lineage_aot", source: ARITHMETIC, expected: ARITHMETIC_EXPECTED },
        BundleCase { name: "lineage_eval", source: &arithmetic_eval, expected: ARITHMETIC_EVAL_EXPECTED },
        BundleCase { name: "boundaries_aot", source: &boundaries_aot, expected: &boundaries_aot_expected },
        BundleCase { name: "boundaries_eval", source: &boundaries_eval, expected: &boundaries_eval_expected },
    ], |source| {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
        out.stdout
    });
}

/// Retains the native boundary corpus independently of the shared program's later eval barrier.
#[test]
fn test_simplexml_type_boundaries_native_bundle() {
    if skip_without_xml_native("test_simplexml_type_boundaries_native_bundle") { return; }
    let marker = "$box = new BoundaryXmlBox();";
    assert_eq!(BOUNDARIES.matches(marker).count(), 1);
    let boundaries = boundary_property_checkpoints(&BOUNDARIES.replace(marker,
        &format!("if ($argc === 2) {{ return; }}\n{marker}")));
    let source = format!("{boundaries}\nif ($argc === 3) {{ return; }}\n{}\nif ($argc === 4) {{ return; }}\n{}",
        REFERENCES.strip_prefix("<?php").unwrap(), GENERATORS.strip_prefix("<?php").unwrap());
    let arguments = BOUNDARIES_EXPECTED.split_once("Cannot assign null").unwrap().0.to_string();
    let mut expected = vec![
        format!("{BOUNDARIES_EXPECTED}{REFERENCES_EXPECTED}{GENERATORS_EXPECTED}"),
        arguments,
        BOUNDARIES_EXPECTED.to_string(),
        format!("{BOUNDARIES_EXPECTED}{REFERENCES_EXPECTED}"),
    ];
    expected.extend(boundary_property_checkpoint_outputs(BOUNDARIES_EXPECTED));
    let (runs, assembly) = compile_and_run_with_heap_debug_and_asm_per_argv(
        &source, &boundary_checkpoint_argv(),
    );
    let expected = expected.iter().map(String::as_str).collect::<Vec<_>>();
    preserve_stdout_mismatches(&source, &assembly, &runs, &expected);
    drop(assembly);
    let mut failures = Vec::new();
    for ((output, expected), checkpoint) in runs.iter().zip(expected).zip([
        "complete", "arguments", "properties", "references", "raw_reflection", "static_properties", "methods", "callables",
        "plain_property", "dynamic_property", "reflection_property",
        "before_nullable_items", "nullable_items_write", "nullable_items_read",
        "before_nullable_node", "nullable_node_write", "nullable_node_read",
        "before_union_write", "before_items_write", "before_static_items_write", "before_hook_write",
        "before_valid_calls", "valid_argument", "valid_reference", "valid_interface", "valid_nullable",
        "valid_iterable", "valid_variadic", "valid_reference_variadic",
    ]) {
        if !output.success || output.stdout != expected
            || !output.stderr.contains("HEAP DEBUG: leak summary: clean")
            || output.stderr.contains("Warning:")
        {
            failures.push(format!("checkpoint={checkpoint}: stdout={} stderr={}", output.stdout, output.stderr));
        }
    }
    assert_eq!(runs.len(), 29);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Isolates eval boundary owners without dropping the original shared native/eval regression.
#[test]
fn test_simplexml_type_boundaries_eval_bundle() {
    if skip_without_xml_native("test_simplexml_type_boundaries_eval_bundle") { return; }
    let source = opaque_fixture(&boundary_property_checkpoints(BOUNDARIES).replace("BoundaryXml", "EvalBoundaryXml"));
    let source = format!("<?php class IndependentBoundaryXmlCapability extends SimpleXMLElement {{}}\n{}",
        source.strip_prefix("<?php").unwrap());
    let expected = BOUNDARIES_EXPECTED.replace("BoundaryXml", "EvalBoundaryXml");
    let mut expected = vec![expected.clone(), expected.clone(), expected.clone(), expected.clone()];
    let property_expected = boundary_property_checkpoint_outputs(&expected[0]).collect::<Vec<_>>();
    expected.extend(property_expected);
    let (runs, assembly) = compile_and_run_with_heap_debug_and_asm_per_argv(&source, &boundary_checkpoint_argv());
    let expected = expected.iter().map(String::as_str).collect::<Vec<_>>();
    preserve_stdout_mismatches(&source, &assembly, &runs, &expected);
    drop(assembly);
    let mut failures = Vec::new();
    for (index, (output, expected)) in runs.iter().zip(expected).enumerate() {
        if !output.success || output.stdout != expected
            || !output.stderr.contains("HEAP DEBUG: leak summary: clean") || output.stderr.contains("Warning:")
        { failures.push(format!("checkpoint={index}: stdout={} stderr={}", output.stdout, output.stderr)); }
    }
    assert_eq!(runs.len(), 29);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Adds early returns without removing any operation from the full boundary program.
fn boundary_property_checkpoints(source: &str) -> String {
    let mut source = source.to_string();
    for (argc, marker) in [
        (5, "// Eval can replace visible locals;"),
        (6, "$lateReturn = new BoundaryXmlReturnChild('<r/>');"),
        (7, "$callback = acceptBoundaryXml(...);"),
        (8, "$hook = new BoundaryXmlHook();"),
        (9, "$property = 'node';"),
        (10, "$instanceProperty = new ReflectionProperty(BoundaryXmlBox::class, 'node');"),
        (11, "// Raw reflection is exposed through eval"),
        (12, "$box->nullableItems = $missing;"),
        (13, "var_dump($box->nullableItems);"),
        (14, "BoundaryXmlBox::$staticNode = $root->present;"),
        (15, "$box->nullable = $root->missing->child;"),
        (16, "var_dump($box->nullable, nullableBoundaryXml($root));"),
        (17, "$returned = presentAliasedBoundaryXml($root);"),
        (18, "try { $box->union = $root->missing->child; }"),
        (19, "try { $box->items = $missing; }"),
        (20, "try { BoundaryXmlBox::$staticItems = $root->missing->child; }"),
        (21, "try { $hook->node = $root->missing->child; }"),
        (22, "acceptBoundaryXml($root->missing);"),
        (23, "$present = $root->present;"),
        (24, "acceptPeerBoundaryXml($root->present);"),
        (25, "acceptNullableUnionBoundaryXml($root->missing->child);"),
        (26, "acceptIterableBoundaryXml($root);"),
        (27, "variadicBoundaryXml(1, $root, named: $root);"),
        (28, "$referencePresentElement = $root;"),
        (29, "echo \"done\\n\";"),
    ] {
        assert_eq!(source.matches(marker).count(), 1, "{marker}");
        source = source.replace(marker, &format!("if ($argc === {argc}) {{ return; }}\n{marker}"));
    }
    source
}

/// Gives the complete program and each diagnostic prefix a distinct runtime argc.
fn boundary_checkpoint_argv() -> Vec<&'static [&'static str]> {
    static ARGUMENTS: [&str; 28] = ["checkpoint"; 28];
    (0..=28).map(|length| &ARGUMENTS[..length]).collect()
}

/// Keeps the same exact stdout expectations through the additional property checkpoints.
fn boundary_property_checkpoint_outputs(expected: &str) -> impl Iterator<Item = String> + '_ {
    let tail = "entered|reference|peer|nullable|iterable|variadic|reference_variadic|done\n";
    let prefix = expected.strip_suffix(tail).expect("valid-call boundary suffix");
    let extra = ["", "entered|", "entered|reference|", "entered|reference|peer|",
        "entered|reference|peer|nullable|", "entered|reference|peer|nullable|iterable|",
        "entered|reference|peer|nullable|iterable|variadic|",
        "entered|reference|peer|nullable|iterable|variadic|reference_variadic|"];
    [24, 36, 45, 48, 21, 22, 23, 29, 29, 30, 49, 49, 51, 25, 27, 28, 48].into_iter().map(move |lines|
        expected.lines().take(lines).collect::<Vec<_>>().join("\n") + "\n")
        .chain(extra.into_iter().map(move |suffix| format!("{prefix}{suffix}")))
}

/// A checked `mixed` attribute read reaches the builtin `ReflectionObject` constructor still
/// boxed: a missing attribute throws PHP's `TypeError`, a present one builds the reflector.
#[test]
fn test_simplexml_attribute_reaches_reflection_object_checked_and_boxed() {
    if skip_without_xml_native("test_simplexml_attribute_reaches_reflection_object_checked_and_boxed") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
$simplexml = simplexml_load_string('<form name="test"></form>');
try { $r = new ReflectionObject($simplexml['missing']); echo "made\n"; }
catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
$r = new ReflectionObject($simplexml['name']); echo "ok\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "ReflectionObject::__construct(): Argument #1 ($object) must be of type object, null given\nok\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
