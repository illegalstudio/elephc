//! Purpose:
//! Preserves XML property-dimension removal through loader unions and erased base objects.
//!
//! Called from:
//! - Managed XML codegen CI for compiled PHP and opaque eval.
//!
//! Key details:
//! - Quiet false/null bases and deferred name conversion retain PHP evaluation order.
//! - Ordinary opaque property storage is removed in place through a property reference.

use crate::support::*;

/// Loader results, XPath values and opaque parameters retain native removal and owner lifetimes.
#[test]
fn test_simplexml_opaque_property_unset_bundle() {
    if skip_without_xml_native("test_simplexml_opaque_property_unset_bundle") { return; }
    let source = r###"<?php
function OpaqueUnsetMixed(mixed $value): void { unset($value->a[0]); }
function OpaqueUnsetObject(object $value): void { unset($value->a[0]); }
function OpaqueUnsetKey(): int { echo 'key|'; return 0; }
class OpaqueUnsetName {
    public function __toString(): string {
        global $computed;
        echo 'convert|'; $computed = simplexml_load_string('<new><a>new</a></new>'); return 'a';
    }
}
class OpaqueUnsetQuietName { public function __toString(): string { echo 'bad-conversion|'; return 'a'; } }
function OpaqueUnsetBase(): mixed { global $computed; echo 'base|'; return $computed; }
function OpaqueUnsetGetName(): OpaqueUnsetName { echo 'name-value|'; return new OpaqueUnsetName(); }
function OpaqueUnsetQuiet(mixed $value): void {
    $name = new OpaqueUnsetQuietName();
    unset($value->a[OpaqueUnsetKey()]); unset($value->{$name}[OpaqueUnsetKey()]); echo 'quiet|';
}
function OpaqueUnsetSwap(): int {
    global $swap; echo 'swap|'; $swap = simplexml_load_string('<new><a>1</a><a>2</a></new>'); return 0;
}
$xml = simplexml_load_string('<r><a>1</a><a>2</a></r>');
unset($xml->a[0]); echo $xml->asXML();
$file = simplexml_load_file('data://text/plain;base64,' . base64_encode('<f><a>1</a><a>2</a></f>'));
unset($file->a[0]); echo $file->asXML();
foreach ($xml->xpath('/r') as $node) { unset($node->a[0]); }
echo $xml->asXML();
$mixed = new SimpleXMLElement('<m><a>1</a><a>2</a></m>');
OpaqueUnsetMixed($mixed); echo $mixed->asXML();
$object = new SimpleXMLElement('<o><a>1</a><a>2</a></o>');
OpaqueUnsetObject($object); echo $object->asXML();
$dynamic = simplexml_load_string('<d><a>1</a><a>2</a></d>'); $name = 'a';
unset($dynamic->{$name}[OpaqueUnsetKey()]); echo $dynamic->asXML();
$computed = simplexml_load_string('<old><a>old</a></old>'); $saved = $computed;
unset(OpaqueUnsetBase()->{OpaqueUnsetGetName()}[OpaqueUnsetKey()]);
echo $saved->asXML(), $computed->asXML();
$swap = simplexml_load_string('<old><a>1</a><a>2</a></old>'); $before = $swap;
unset($swap->a[OpaqueUnsetSwap()]); echo $before->asXML(), $swap->asXML();
OpaqueUnsetQuiet(false); OpaqueUnsetQuiet(null);
unset($xml, $file, $node, $mixed, $object, $dynamic, $computed, $saved, $swap, $before, $name);
"###;
    let renamed = source.replace("OpaqueUnset", "EvalOpaqueUnset");
    let body = renamed.strip_prefix("<?php").unwrap().replace('\\', "\\\\").replace('\'', "\\'");
    let eval = format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);");
    let expected = "<?xml version=\"1.0\"?>\n<r><a>2</a></r>\n<?xml version=\"1.0\"?>\n<f><a>2</a></f>\n<?xml version=\"1.0\"?>\n<r/>\n<?xml version=\"1.0\"?>\n<m><a>2</a></m>\n<?xml version=\"1.0\"?>\n<o><a>2</a></o>\nkey|<?xml version=\"1.0\"?>\n<d><a>2</a></d>\nbase|name-value|key|convert|<?xml version=\"1.0\"?>\n<old/>\n<?xml version=\"1.0\"?>\n<new><a>new</a></new>\nswap|<?xml version=\"1.0\"?>\n<old><a>1</a><a>2</a></old>\n<?xml version=\"1.0\"?>\n<new><a>2</a></new>\nkey|key|quiet|key|key|quiet|";
    let widened_name = r#"<?php
function unsetWidenedNativeName(mixed $target): void {
    $name = str_repeat('a', 1);
    unset($target->{$name}[0]);
    $name = json_decode('{}');
    echo gettype($name), '|';
}
$xml = new SimpleXMLElement('<w><a>1</a><a>2</a></w>');
unsetWidenedNativeName($xml);
echo $xml->asXML();
unset($xml);
"#;
    assert_bundle_with(&[
        BundleCase { name: "opaque_property_unset_aot", source, expected },
        BundleCase { name: "opaque_property_unset_eval", source: &eval, expected },
        BundleCase { name: "opaque_unset_widened_name", source: widened_name,
            expected: "object|<?xml version=\"1.0\"?>\n<w><a>2</a></w>\n" },
    ], |source| {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
        out.stdout
    });
}

/// Ordinary opaque property storage removes the element in place like php, keeping copy-on-write.
///
/// The receiver's class is known only at run time (a `mixed` parameter), so the removal binds the
/// property by reference. A plain object, a second holder of the same array, and a protected
/// property reached from its declaring class on a subclass instance (Symfony's
/// `unset($container->loading[$id])` in `finally`) each keep php's result. It used to raise
/// "Unsupported unset(): opaque array property storage has no attached removal path".
/// Oracle: `php -n` prints `{"1":2}|{"1":2,"2":3}|[1,2,3]|["y"]`.
#[test]
fn test_simplexml_opaque_ordinary_property_unset_error() {
    if skip_without_xml_native("test_simplexml_opaque_ordinary_property_unset_error") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
function removeOpaqueOrdinaryProperty(mixed $value): void { unset($value->a[0]); }
class OpaqueLoading {
    protected array $loading = [];
    public function add(string $k): void { $this->loading[$k] = true; }
    public function keys(): string { return json_encode(array_keys($this->loading)); }
    public static function drop(mixed $container, string $id): void {
        try { unset($container->loading[$id]); } finally { unset($container->loading['gone']); }
    }
}
class OpaqueLoadingSub extends OpaqueLoading {}
$xml = new SimpleXMLElement('<r/>');
$ordinary = new stdClass(); $ordinary->a = [1, 2];
removeOpaqueOrdinaryProperty($ordinary);
echo json_encode($ordinary->a), '|';
$copy = [1, 2, 3]; $holder = new stdClass(); $holder->a = $copy;
removeOpaqueOrdinaryProperty($holder);
echo json_encode($holder->a), '|', json_encode($copy), '|';
$sub = new OpaqueLoadingSub(); $sub->add('x'); $sub->add('y'); $sub->add('gone');
OpaqueLoading::drop($sub, 'x');
OpaqueLoading::drop($sub, 'missing');
echo $sub->keys();
unset($ordinary, $xml, $holder, $copy, $sub);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
    assert_eq!(out.stdout, "{\"1\":2}|{\"1\":2,\"2\":3}|[1,2,3]|[\"y\"]");
}

/// A property name computed at run time removes its array element like php, with copy-on-write.
///
/// `unset($value->$name[$key])` on an opaque receiver used to raise "Unsupported unset(): opaque
/// array property storage has no attached removal path". Covers a dynamic stdClass property, a
/// shared array, a protected declared property reached from its declaring class on a subclass
/// instance, a public declared one, and a name that does not exist (a no-op).
/// Oracle: `php -n` prints `{"0":1,"2":3}|{"q":2}|{"p":1,"q":2}|["y"]|{"1":20,"2":30}|false`.
#[test]
fn test_simplexml_opaque_dynamic_name_property_unset() {
    if skip_without_xml_native("test_simplexml_opaque_dynamic_name_property_unset") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
class DynLoading {
    protected array $loading = ['x' => true, 'y' => true];
    public $plain = [10, 20, 30];
    public function keys(): string { return json_encode(array_keys($this->loading)); }
    public static function drop(mixed $c, string $prop, string $id): void { unset($c->$prop[$id]); }
}
class DynLoadingSub extends DynLoading {}
function dropDynamic(mixed $value, string $name, mixed $key): void { unset($value->$name[$key]); }
$xml = new SimpleXMLElement('<r/>');
$std = new stdClass(); $std->list = [1, 2, 3];
dropDynamic($std, 'list', 1);
echo json_encode($std->list), '|';
$shared = ['p' => 1, 'q' => 2]; $holder = new stdClass(); $holder->map = $shared;
dropDynamic($holder, 'map', 'p');
echo json_encode($holder->map), '|', json_encode($shared), '|';
$sub = new DynLoadingSub();
DynLoading::drop($sub, 'loading', 'x');
DynLoading::drop($sub, 'loading', 'missing');
dropDynamic($sub, 'plain', 0);
echo $sub->keys(), '|', json_encode($sub->plain), '|';
dropDynamic($std, 'absent', 0);
echo json_encode(isset($std->absent));
unset($std, $xml, $holder, $shared, $sub);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
    assert_eq!(out.stdout, "{\"0\":1,\"2\":3}|{\"q\":2}|{\"p\":1,\"q\":2}|[\"y\"]|{\"1\":20,\"2\":30}|false");
}

/// `unset($erased[$i]['key'])` removes a key of an element of erased array storage like php.
///
/// The element is a storage place, so the removal could not work on a detached copy and raised
/// "Unsupported unset(): erased array storage has no attached removal path". Symfony's
/// `ErrorHandler::cleanTrace()` writes `unset($lightTrace[$i]['args'], $lightTrace[$i]['object'])`
/// and every console command that reached it printed nothing. The element is read, shortened and
/// written back, a missing path stays a no-op, and the caller's array keeps its other holders.
/// Oracle: `php -n` prints `[{"file":"a"},{"file":"b"}]|[{"file":"a","args":[1],"object":2},{"file":"b","args":[3]}]|{"a":{"b":{"y":2}},"c":3}|{"a":{"b":{"x":1,"y":2}},"c":3}|{"z":1}`.
#[test]
fn test_simplexml_erased_element_unset_removes_the_key() {
    if skip_without_xml_native("test_simplexml_erased_element_unset_removes_the_key") { return; }
    let out = compile_and_run_with_heap_debug(r#"<?php
function stripTrace(mixed $trace): mixed {
    for ($i = 0; isset($trace[$i]); ++$i) {
        unset($trace[$i]['args'], $trace[$i]['object']);
    }
    return $trace;
}
function stripDeep(mixed $data, string $k): mixed {
    unset($data['a']['b'][$k]);
    unset($data['missing']['x']);
    return $data;
}
$xml = new SimpleXMLElement('<r/>');
$t = [['file' => 'a', 'args' => [1], 'object' => 2], ['file' => 'b', 'args' => [3]]];
echo json_encode(stripTrace($t)), '|', json_encode($t), '|';
$d = ['a' => ['b' => ['x' => 1, 'y' => 2]], 'c' => 3];
echo json_encode(stripDeep($d, 'x')), '|', json_encode($d), '|';
echo json_encode(stripDeep(['z' => 1], 'x'));
unset($xml);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
    assert_eq!(out.stdout, "[{\"file\":\"a\"},{\"file\":\"b\"}]|[{\"file\":\"a\",\"args\":[1],\"object\":2},{\"file\":\"b\",\"args\":[3]}]|{\"a\":{\"b\":{\"y\":2}},\"c\":3}|{\"a\":{\"b\":{\"x\":1,\"y\":2}},\"c\":3}|{\"z\":1}");
}

/// Nullable holders, runtime holder classes and typed dynamic XML names keep handle mutations.
#[test]
fn test_simplexml_opaque_unset_holders_bundle() {
    if skip_without_xml_native("test_simplexml_opaque_unset_holders_bundle") { return; }
    let source = r###"<?php
interface OpaqueUnsetHolderMarker {}
class OpaqueUnsetPage implements OpaqueUnsetHolderMarker {
    public SimpleXMLElement $xml;
    public function __construct(SimpleXMLElement $xml) { $this->xml = $xml; }
}
class OpaqueUnsetUninitialized { public SimpleXMLElement $absent; }
class OpaqueUnsetBox {
    public ArrayObject $bag;
    public function __construct() { $this->bag = new ArrayObject(['k' => 1, 'j' => 2]); }
}
function OpaqueUnsetPageDrop(?OpaqueUnsetPage $page): void { unset($page->xml['id']); }
function OpaqueUnsetBoxDrop(?OpaqueUnsetBox $box): void { unset($box->bag['k']); }
function OpaqueUnsetHolderDrop(object $holder): void { unset($holder->xml['id']); }
function OpaqueUnsetMarkerDrop(OpaqueUnsetHolderMarker $holder): void { unset($holder->xml['id']); }
function OpaqueUnsetMissing(object $holder): void { unset($holder->absent['id']); }
class OpaqueUnsetGetter {
    public SimpleXMLElement $xml;
    public function __construct(SimpleXMLElement $xml) { $this->xml = $xml; }
    public function __isset(string $name): bool { echo 'bad-isset|'; return false; }
    public function __get(string $name): mixed { echo 'get|'; return $this->xml; }
}
class OpaqueUnsetDerived extends SimpleXMLElement {
    public function removeNamed(string $name): void { unset($this->{$name}[0]); }
}
$page = new OpaqueUnsetPage(new SimpleXMLElement('<p id="1" keep="2"/>'));
OpaqueUnsetPageDrop($page); OpaqueUnsetPageDrop(null); echo $page->xml->asXML();
$box = new OpaqueUnsetBox(); OpaqueUnsetBoxDrop($box); OpaqueUnsetBoxDrop(null); echo json_encode($box->bag->getArrayCopy()), '|';
$holder = new OpaqueUnsetPage(new SimpleXMLElement('<o id="1" keep="2"/>'));
OpaqueUnsetHolderDrop($holder); echo $holder->xml->asXML();
$marker = new OpaqueUnsetPage(new SimpleXMLElement('<i id="1" keep="2"/>'));
OpaqueUnsetMarkerDrop($marker); echo $marker->xml->asXML();
$missing = new stdClass(); OpaqueUnsetMissing($missing);
echo json_encode($missing), '|';
$missing->absent = null; OpaqueUnsetMissing($missing); echo 'null|';
$uninitialized = new OpaqueUnsetUninitialized(); OpaqueUnsetMissing($uninitialized); echo 'uninitialized|';
$getter = new OpaqueUnsetGetter(new SimpleXMLElement('<g id="1" keep="2"/>'));
OpaqueUnsetMissing($getter); echo $getter->xml->asXML();
$typed = new SimpleXMLElement('<t><a>1</a><a>2</a></t>'); $name = 'a';
unset($typed->{$name}[0]); echo $typed->asXML();
$derived = new OpaqueUnsetDerived('<d><a>1</a><a>2</a></d>');
$derived->removeNamed($name); echo $derived->asXML();
$chain = new SimpleXMLElement('<c><child><a>1</a><a>2</a></child></c>');
unset($chain->child->{$name}[0]); echo $chain->asXML();
unset($chain->missing->{$name}[0]); echo $chain->asXML();
function OpaqueUnsetObserveKey(): int {
    global $observed; echo 'key-sees:', trim($observed->asXML()), '|'; return 0;
}
function OpaqueUnsetThrowKey(): int { throw new RuntimeException('throw-key'); }
function OpaqueUnsetReplaceIntermediate(): int {
    global $delayed; $delayed = new SimpleXMLElement('<new/>'); return 0;
}
function OpaqueUnsetComputedIntermediate(): SimpleXMLElement {
    global $computedIntermediate; echo 'root|'; return $computedIntermediate;
}
$observed = new SimpleXMLElement('<observe/>');
unset($observed->a->b[OpaqueUnsetObserveKey()]); echo $observed->asXML();
$throwing = new SimpleXMLElement('<throwing/>');
try { unset($throwing->a->b[OpaqueUnsetThrowKey()]); }
catch (RuntimeException $error) { echo $error->getMessage(), '|'; }
echo $throwing->asXML();
$computedIntermediate = new SimpleXMLElement('<computed-throw/>');
try { unset(OpaqueUnsetComputedIntermediate()->a->b[OpaqueUnsetThrowKey()]); }
catch (RuntimeException $error) { echo $error->getMessage(), '|'; }
$delayed = new SimpleXMLElement('<old/>'); $savedIntermediate = $delayed;
unset($delayed->a->b[OpaqueUnsetReplaceIntermediate()]);
echo $savedIntermediate->asXML(), $delayed->asXML();
$computedIntermediate = new SimpleXMLElement('<computed/>');
unset(OpaqueUnsetComputedIntermediate()->a->b[OpaqueUnsetReplaceIntermediate()]);
echo $computedIntermediate->asXML();
unset($page, $box, $holder, $marker, $missing, $uninitialized, $getter, $typed, $derived, $chain, $name,
    $observed, $throwing, $error, $delayed, $savedIntermediate, $computedIntermediate);
"###;
    let renamed = source.replace("OpaqueUnset", "EvalOpaqueUnset");
    let body = renamed.strip_prefix("<?php").unwrap().replace('\\', "\\\\").replace('\'', "\\'");
    let eval = format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);");
    let expected = "<?xml version=\"1.0\"?>\n<p keep=\"2\"/>\n{\"j\":2}|<?xml version=\"1.0\"?>\n<o keep=\"2\"/>\n<?xml version=\"1.0\"?>\n<i keep=\"2\"/>\n{\"absent\":null}|null|uninitialized|get|<?xml version=\"1.0\"?>\n<g keep=\"2\"/>\n<?xml version=\"1.0\"?>\n<t><a>2</a></t>\n<?xml version=\"1.0\"?>\n<d><a>2</a></d>\n<?xml version=\"1.0\"?>\n<c><child><a>2</a></child></c>\n<?xml version=\"1.0\"?>\n<c><child><a>2</a></child><missing/></c>\nkey-sees:<?xml version=\"1.0\"?>\n<observe/>|<?xml version=\"1.0\"?>\n<observe><a/></observe>\nthrow-key|<?xml version=\"1.0\"?>\n<throwing/>\nroot|throw-key|<?xml version=\"1.0\"?>\n<old/>\n<?xml version=\"1.0\"?>\n<new><a/></new>\nroot|<?xml version=\"1.0\"?>\n<computed><a/></computed>\n";
    assert_bundle_with(&[
        BundleCase { name: "opaque_holders_aot", source, expected },
        BundleCase { name: "opaque_holders_eval", source: &eval, expected },
    ], |source| {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
        out.stdout
    });
}

/// Isolates native ArrayObject construction, typed eval storage, unset dispatch and array return.
#[test]
fn test_simplexml_eval_arrayobject_unset_stages_bundle() {
    if skip_without_xml_native("test_simplexml_eval_arrayobject_unset_stages_bundle") { return; }
    let (runs, _) = compile_and_run_with_heap_debug_and_asm_per_argv(r###"<?php
$keep = new ArrayObject(['k' => 1, 'j' => 2]);
if ($argc < 0) { echo json_encode($keep->getArrayCopy()); }
$xml = new SimpleXMLElement('<r/>');
$source = '
class StagedEvalUnsetBox {
    public ArrayObject $bag;
    public function __construct() { $this->bag = new ArrayObject(["k" => 1, "j" => 2]); }
}
function StagedEvalUnsetDrop(?StagedEvalUnsetBox $box): void { unset($box->bag["k"]); }
';
if ($argc === 1) { $source .= '$bag = new ArrayObject(["k" => 1, "j" => 2]); echo "constructed|"; unset($bag);'; }
if ($argc === 2) { $source .= '$box = new StagedEvalUnsetBox(); echo "stored|"; unset($box);'; }
if ($argc === 3) { $source .= '$box = new StagedEvalUnsetBox(); StagedEvalUnsetDrop($box); StagedEvalUnsetDrop(null); echo "removed|"; unset($box);'; }
if ($argc === 4) { $source .= '$box = new StagedEvalUnsetBox(); StagedEvalUnsetDrop($box); echo json_encode($box->bag->getArrayCopy()), "|"; unset($box);'; }
eval($source);
unset($source, $xml, $keep);
"###, &[&[], &["store"], &["unset", "null"], &["copy", "array", "return"]]);
    for ((stage, expected), out) in [
        ("native constructor", "constructed|"), ("typed eval property", "stored|"),
        ("native offsetUnset", "removed|"), ("native getArrayCopy", "{\"j\":2}|"),
    ].into_iter().zip(runs) {
        assert!(out.success, "{stage}: stdout={} stderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "{stage}");
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{stage}: {}", out.stderr);
    }
}

/// Unresolved reference-returning calls fail explicitly while object handles remain mutable.
#[test]
fn test_simplexml_opaque_unset_reference_calls() {
    if skip_without_xml_native("test_simplexml_opaque_unset_reference_calls") { return; }
    let out = compile_and_run_with_heap_debug(r###"<?php
class OpaqueUnsetRefBag {
    public mixed $data = ['a' => 1, 'b' => 2];
    public function &bag(): mixed { return $this->data; }
}
class OpaqueUnsetOtherBag { public function bag(int $unused): mixed { return []; } }
function OpaqueUnsetAmbiguous(mixed $holder): void { unset($holder->bag()['a']); }
class OpaqueUnsetParentBag { public function bag(): mixed { return []; } }
class OpaqueUnsetChildBag extends OpaqueUnsetParentBag {
    public mixed $data = ['a' => 1, 'b' => 2];
    public function &bag(): mixed { return $this->data; }
}
function OpaqueUnsetOverride(OpaqueUnsetParentBag $holder): void { unset($holder->bag()['a']); }
function OpaqueUnsetByValue(): mixed { return ['a' => 1, 'b' => 2]; }
function OpaqueUnsetReferenceData(): mixed { return ['a' => 1, 'b' => 2]; }
$xml = new SimpleXMLElement('<r a="1" b="2"/>');
$data = OpaqueUnsetReferenceData();
$ref = function &() use (&$data): mixed { return $data; };
try { unset($ref()['a']); } catch (Error $error) { echo $error->getMessage(), '|'; }
echo json_encode($data), '|';
$bag = new OpaqueUnsetRefBag();
try { OpaqueUnsetAmbiguous($bag); } catch (Error $error) { echo $error->getMessage(), '|'; }
echo json_encode($bag->data), '|';
$child = new OpaqueUnsetChildBag();
try { OpaqueUnsetOverride($child); } catch (Error $error) { echo $error->getMessage(), '|'; }
echo json_encode($child->data), '|';
unset(OpaqueUnsetByValue()['a']); echo 'value|';
$handle = function () use ($xml): mixed { return $xml; };
unset($handle()['a']); echo $xml->asXML();
class OpaqueUnsetRefGetter {
    public mixed $data;
    public function __construct(SimpleXMLElement $xml) { $this->data = $xml; }
    public function &__get(string $name): mixed { return $this->data; }
}
class OpaqueUnsetTypedRefGetter {
    public SimpleXMLElement $data;
    public function __construct(SimpleXMLElement $xml) { $this->data = $xml; }
    public function &__get(string $name): SimpleXMLElement { return $this->data; }
}
function OpaqueUnsetRefGetterDrop(object $holder): void { unset($holder->value['a']); }
$refXml = new SimpleXMLElement('<g a="1" b="2"/>');
$refGetter = new OpaqueUnsetRefGetter($refXml); OpaqueUnsetRefGetterDrop($refGetter);
echo $refXml->asXML();
$typedRefXml = new SimpleXMLElement('<t a="1" b="2"/>');
$typedRefGetter = new OpaqueUnsetTypedRefGetter($typedRefXml); OpaqueUnsetRefGetterDrop($typedRefGetter);
echo $typedRefXml->asXML();
unset($handle, $ref, $data, $bag, $child, $xml, $error, $refXml, $refGetter, $typedRefXml, $typedRefGetter);
"###);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
    let message = "Unsupported unset(): array result of an unresolved or overridable call has no attached removal path";
    assert_eq!(out.stdout, format!("{message}|{{\"a\":1,\"b\":2}}|{message}|{{\"a\":1,\"b\":2}}|{message}|{{\"a\":1,\"b\":2}}|value|<?xml version=\"1.0\"?>\n<r b=\"2\"/>\n<?xml version=\"1.0\"?>\n<g b=\"2\"/>\n<?xml version=\"1.0\"?>\n<t b=\"2\"/>\n"));
}

/// Unset property fetches materialize XML names while dimension fetches never append siblings.
#[test]
fn test_simplexml_unset_traversal_modes_bundle() {
    if skip_without_xml_native("test_simplexml_unset_traversal_modes_bundle") { return; }
    let source = r###"<?php
class UnsetTraversalStatic {
    public static ?SimpleXMLElement $xml = null;
    public static SimpleXMLElement $typed;
}
class UnsetTraversalName {
    public function __toString(): string { echo 'bad-conversion|'; return 'b'; }
}
function UnsetTraversalSwap(): int {
    UnsetTraversalStatic::$xml = new SimpleXMLElement('<s><a>1</a><a>2</a></s>'); return 0;
}
function UnsetTraversalTypedSwap(): int {
    UnsetTraversalStatic::$typed = new SimpleXMLElement('<new/>'); return 0;
}
function UnsetTraversalTypedLocal(): void {
    $xml = new SimpleXMLElement('<local/>');
    unset($xml->a->b[0]); echo $xml->asXML();
    $final = new SimpleXMLElement('<final/>');
    unset($final->m[1]); $name = 'k'; unset($final->{$name}['id']);
    echo $final->asXML();
}
class UnsetTraversalBox { public mixed $value; }
function UnsetTraversalOrdinaryContainers(): void {
    $items = [new SimpleXMLElement('<list><b>1</b><b>2</b></list>')];
    unset($items[1]->b->c[0], $items[1][0]->b[0]);
    echo count($items), '|';
    unset($items[0]->b[0]); echo $items[0]->asXML();
    $map = ['only' => new SimpleXMLElement('<map><a><b/></a></map>')];
    unset($map['absent']->a->b[0]); echo count($map), '|', $map['only']->asXML();
    $boxes = [new UnsetTraversalBox()]; $boxes[0]->value = new SimpleXMLElement('<box><b/></box>');
    unset($boxes[3]->value->b[0]); echo count($boxes), '|', $boxes[0]->value->asXML();
    $bag = new ArrayObject([new SimpleXMLElement('<bag><b>1</b><b>2</b></bag>')]);
    unset($bag[0]->b[0]); echo $bag[0]->asXML();
}
function UnsetTraversalDimensions(): void {
    $xml = new SimpleXMLElement('<r><a/></r>');
    unset($xml->a[1]->b[0]); echo $xml->asXML();
    unset($xml->a[3]->b[0]); echo $xml->asXML();
    $view = $xml->a; unset($view[2]->q[0]); echo $xml->asXML();
    $name = new UnsetTraversalName();
    unset($xml->a[1]->{$name}[0]); echo $xml->asXML();
    unset($xml->a[1]->{$name}->q[0]); echo $xml->asXML();
    $existing = new SimpleXMLElement('<existing><a><b>1</b><b>2</b></a></existing>');
    unset($existing->a[0]->b[0]); echo $existing->asXML();
    $rows = json_decode('[]', true); unset($rows['missing']->b[0]);
    echo json_encode($rows), '|';
}
set_error_handler(function(int $level, string $message): bool {
    echo $level, ':', $message, '|'; return true;
});
UnsetTraversalTypedLocal(); UnsetTraversalDimensions(); UnsetTraversalOrdinaryContainers();
restore_error_handler();
UnsetTraversalStatic::$xml = new SimpleXMLElement('<r><a>1</a></r>');
$old = UnsetTraversalStatic::$xml;
unset(UnsetTraversalStatic::$xml->a[UnsetTraversalSwap()]);
echo $old->asXML(), UnsetTraversalStatic::$xml->asXML();
UnsetTraversalStatic::$typed = new SimpleXMLElement('<old/>');
$typedOld = UnsetTraversalStatic::$typed; $name = 'b';
unset(UnsetTraversalStatic::$typed->a->{$name}[UnsetTraversalTypedSwap()]);
echo $typedOld->asXML(), UnsetTraversalStatic::$typed->asXML();
UnsetTraversalStatic::$xml = null;
unset($old, $typedOld, $name);
"###;
    let renamed = source.replace("UnsetTraversal", "EvalUnsetTraversal");
    let body = renamed.strip_prefix("<?php").unwrap().replace('\\', "\\\\").replace('\'', "\\'");
    let eval = format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);");
    let expected = "<?xml version=\"1.0\"?>\n<local><a/></local>\n<?xml version=\"1.0\"?>\n<final><m/><k/></final>\n8:Indirect modification of overloaded element of SimpleXMLElement has no effect|<?xml version=\"1.0\"?>\n<r><a/></r>\n8:Indirect modification of overloaded element of SimpleXMLElement has no effect|<?xml version=\"1.0\"?>\n<r><a/></r>\n8:Indirect modification of overloaded element of SimpleXMLElement has no effect|<?xml version=\"1.0\"?>\n<r><a/></r>\n8:Indirect modification of overloaded element of SimpleXMLElement has no effect|<?xml version=\"1.0\"?>\n<r><a/></r>\n8:Indirect modification of overloaded element of SimpleXMLElement has no effect|<?xml version=\"1.0\"?>\n<r><a/></r>\n<?xml version=\"1.0\"?>\n<existing><a><b>2</b></a></existing>\n[]|1|<?xml version=\"1.0\"?>\n<list><b>2</b></list>\n1|<?xml version=\"1.0\"?>\n<map><a><b/></a></map>\n1|<?xml version=\"1.0\"?>\n<box><b/></box>\n<?xml version=\"1.0\"?>\n<bag><b>2</b></bag>\n<?xml version=\"1.0\"?>\n<r><a>1</a></r>\n<?xml version=\"1.0\"?>\n<s><a>2</a></s>\n<?xml version=\"1.0\"?>\n<old/>\n<?xml version=\"1.0\"?>\n<new><a/></new>\n";
    assert_bundle_with(&[
        BundleCase { name: "unset_traversal_aot", source, expected },
        BundleCase { name: "unset_traversal_eval", source: &eval, expected },
    ], |source| {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        assert!(!out.stderr.contains("Warning:") && !out.stderr.contains("Notice:"), "{}", out.stderr);
        out.stdout
    });
}
