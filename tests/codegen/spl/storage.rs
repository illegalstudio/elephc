//! Purpose:
//! End-to-end tests for SPL storage iterator classes.
//! Covers EmptyIterator, ArrayIterator, and ArrayObject as Phase 5 storage foundations.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the SPL test module.
//!
//! Key details:
//! - ArrayIterator and ArrayObject preserve insertion-order keys through Mixed keys/values storage.

/// Opaque eval mutates attached SPL cells without replaying a stale offsetSet copy.
#[test]
fn test_opaque_eval_spl_nested_write_keeps_attached_storage_through_reentry() {
    let (out, assembly) = crate::support::compile_and_run_with_heap_debug_and_asm(r#"<?php
class EvalSplReplacement { public string $label = 'new'; }
class EvalSplRetired {
    public function __destruct() {
        global $evalSpl;
        echo $evalSpl['x'][0]->label, '|';
        $evalSpl['x'] = ['retargeted'];
    }
}
class EvalSplSetter extends ArrayObject {
    public function offsetSet(mixed $key, mixed $value): void { echo 'unexpected-set|'; }
}
$copyControl = new ArrayObject(['x' => [1]]);
$copySubclass = new EvalSplSetter(['x' => [1]]);
$control = $argc > 0 ? 'echo "control|";
$firstCopy = $copyControl->getArrayCopy(); echo "control-copy|";
echo json_encode($firstCopy), "|";
$secondCopy = $copySubclass->getArrayCopy(); echo "control-subclass-copy|";
echo json_encode($secondCopy), "|";
unset($firstCopy, $secondCopy);' : '';
eval($control);
unset($copyControl, $copySubclass, $control);
$evalSpl = new ArrayObject(['x' => [new EvalSplRetired()]]);
$evalSetter = new EvalSplSetter(['x' => [1]]);
$source = $argc > 0 ? '$evalSpl["x"][0] = new EvalSplReplacement();
echo "replaced|";
$evalSetter["x"][] = 2;
echo "appended|";
$firstCopy = $evalSpl->getArrayCopy(); echo "updated-copy|";
echo json_encode($firstCopy), "|";
$secondCopy = $evalSetter->getArrayCopy(); echo "subclass-copy|";
echo json_encode($secondCopy), "|";
unset($firstCopy, $secondCopy);
return json_encode($evalSpl->getArrayCopy()) . "|" . json_encode($evalSetter->getArrayCopy());' : '';
echo eval($source);
unset($evalSetter, $evalSpl);
"#);
    let copy_slots: Vec<_> = assembly.lines().filter(|line|
        line.contains("getarraycopy") && line.ends_with(':')).take(8).collect();
    assert!(out.success, "stdout={} stderr={} copy slots={copy_slots:?}", out.stdout, out.stderr);
    assert_eq!(out.stdout, concat!(
        "control|control-copy|{\"x\":[1]}|control-subclass-copy|{\"x\":[1]}|",
        "new|replaced|appended|updated-copy|{\"x\":[\"retargeted\"]}|subclass-copy|{\"x\":[1,2]}|",
        "{\"x\":[\"retargeted\"]}|{\"x\":[1,2]}"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Interface erasure preserves attached SPL writes and ordinary value/reference getters.
#[test]
fn test_spl_nested_writes_through_array_access_interface_preserve_user_getters() {
    let out = crate::support::compile_and_run_with_heap_debug(r#"<?php
class InterfaceNestedValue implements ArrayAccess {
    public mixed $items = [1];
    public function offsetExists(mixed $key): bool { return true; }
    public function offsetGet(mixed $key): mixed { return $this->items; }
    public function offsetSet(mixed $key, mixed $value): void { echo 'unexpected-set|'; }
    public function offsetUnset(mixed $key): void {}
}
class InterfaceNestedReference implements ArrayAccess {
    public mixed $items;
    public function __construct() { $this->items = new ArrayObject([1]); }
    public function offsetExists(mixed $key): bool { return true; }
    public function &offsetGet(mixed $key): mixed { return $this->items; }
    public function offsetSet(mixed $key, mixed $value): void { echo 'unexpected-set|'; }
    public function offsetUnset(mixed $key): void {}
}
class InterfaceNestedSetter extends ArrayObject {
    public function offsetSet(mixed $key, mixed $value): void { echo 'unexpected-set|'; }
}
function interfaceNestedKey(): string { echo 'key|'; return 'x'; }
function interfaceNestedWrite(ArrayAccess $receiver): void { $receiver[interfaceNestedKey()][] = 2; }
$object = new ArrayObject(['x' => [1]]); interfaceNestedWrite($object);
echo json_encode($object->getArrayCopy()), '|';
$iterator = new ArrayIterator(['x' => [1]]); interfaceNestedWrite($iterator);
echo json_encode($iterator->getArrayCopy()), '|';
$setter = new InterfaceNestedSetter(['x' => [1]]); interfaceNestedWrite($setter);
echo json_encode($setter->getArrayCopy()), '|';
set_error_handler(function(int $severity, string $message, string $file, int $line): bool { return true; });
$value = new InterfaceNestedValue(); interfaceNestedWrite($value);
restore_error_handler(); echo json_encode($value->items), '|';
$reference = new InterfaceNestedReference(); interfaceNestedWrite($reference);
echo json_encode($reference->items->getArrayCopy());
unset($reference, $value, $setter, $iterator, $object);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "key|{\"x\":[1,2]}|key|{\"x\":[1,2]}|key|{\"x\":[1,2]}|key|[1]|key|[1,2]");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Destructors observe published nested replacements, even when throwing or retargeting the parent.
#[test]
fn test_spl_and_mixed_nested_overwrite_publication_survives_destructor_reentry() {
    let out = crate::support::compile_and_run_with_heap_debug(r#"<?php
class NestedPublicationNew { public string $label = 'new'; }
class SplPublicationOld {
    public bool $throwing = false; public bool $retarget = false;
    public function __destruct() {
        global $splPublication;
        echo $splPublication['x'][0]->label, '|';
        if ($this->retarget) { $splPublication['x'] = ['retargeted']; }
        if ($this->throwing) { throw new Exception('retired'); }
    }
}
class MixedPublicationOld {
    public bool $throwing = false; public bool $retarget = false;
    public function __destruct() {
        global $mixedPublication;
        echo $mixedPublication['x'][0]->label, '|';
        if ($this->retarget) { $mixedPublication['x'] = ['retargeted']; }
        if ($this->throwing) { throw new Exception('retired'); }
    }
}
function makeSplPublication(bool $throwing, bool $retarget): ArrayObject {
    $old = new SplPublicationOld(); $old->throwing = $throwing; $old->retarget = $retarget;
    return new ArrayObject(['x' => [$old]]);
}
function makeMixedPublication(bool $throwing, bool $retarget): mixed {
    $old = new MixedPublicationOld(); $old->throwing = $throwing; $old->retarget = $retarget;
    return ['x' => [$old]];
}
$splPublication = makeSplPublication(false, false);
$splPublication['x'][0] = new NestedPublicationNew(); echo $splPublication['x'][0]->label, '|';
unset($splPublication);
$splPublication = makeSplPublication(true, false);
try { $splPublication['x'][0] = new NestedPublicationNew(); }
catch (Exception $error) { echo $error->getMessage(), '|'; unset($error); }
echo $splPublication['x'][0]->label, '|'; unset($splPublication);
$splPublication = makeSplPublication(false, true);
$splPublication['x'][0] = new NestedPublicationNew(); echo $splPublication['x'][0], '|';
unset($splPublication);
$mixedPublication = makeMixedPublication(false, false);
$mixedPublication['x'][0] = new NestedPublicationNew(); echo $mixedPublication['x'][0]->label, '|';
unset($mixedPublication);
$mixedPublication = makeMixedPublication(true, false);
try { $mixedPublication['x'][0] = new NestedPublicationNew(); }
catch (Exception $error) { echo $error->getMessage(), '|'; unset($error); }
echo $mixedPublication['x'][0]->label, '|'; unset($mixedPublication);
$mixedPublication = makeMixedPublication(false, true);
$mixedPublication['x'][0] = new NestedPublicationNew(); echo $mixedPublication['x'][0], '|';
unset($mixedPublication);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "new|new|new|retired|new|new|retargeted|new|new|new|retired|new|new|retargeted|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Attached SPL writes detach snapshots and clones, including missing and runtime-boxed parents.
#[test]
fn test_spl_nested_writes_preserve_storage_snapshots_and_getter_overrides() {
    let out = crate::support::compile_and_run_with_heap_debug(r#"<?php
class NestedStorageSetter extends ArrayObject {
    public function offsetSet(mixed $key, mixed $value): void { echo 'unexpected-setter|'; }
}
class NestedStorageGetter extends ArrayObject {
    public function offsetGet(mixed $key): mixed { echo 'get|'; return parent::offsetGet($key); }
}
function nestedStorageBox(): mixed { return new ArrayIterator(['x' => [1]]); }
$a = new ArrayObject(['x' => [1]]); $snapshot = $a->getArrayCopy(); $clone = clone $a;
$a['x'][] = 2; $a['missing']['n'] = 3;
echo json_encode($a->getArrayCopy()), '|', json_encode($snapshot), '|', json_encode($clone->getArrayCopy()), '|';
$iterator = nestedStorageBox(); $iterator['x'][] = 4; $iterator['missing']['n'] = 5;
echo json_encode($iterator->getArrayCopy()), '|';
$setter = new NestedStorageSetter(['x' => [1]]); $setter['x'][] = 6;
echo json_encode($setter->getArrayCopy()), '|';
set_error_handler(function(int $severity, string $message, string $file, int $line): bool { return true; });
$getter = new NestedStorageGetter(['x' => [1]]); $getter['x'][] = 7;
restore_error_handler(); echo json_encode($getter->getArrayCopy());
unset($getter, $setter, $iterator, $clone, $snapshot, $a);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"x\":[1,2],\"missing\":{\"n\":3}}|{\"x\":[1]}|{\"x\":[1]}|{\"x\":[1,4],\"missing\":{\"n\":5}}|{\"x\":[1,6]}|get|{\"x\":[1]}");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

use crate::support::*;

/// Verifies that storage classes are declared and implement contracts.
#[test]
fn test_storage_classes_are_declared_and_implement_contracts() {
    let out = compile_and_run(
        r#"<?php
var_dump(class_exists("EmptyIterator"));
var_dump(class_exists("ArrayIterator"));
var_dump(class_exists("ArrayObject"));
var_dump(new EmptyIterator() instanceof Iterator);
var_dump(new ArrayIterator([]) instanceof SeekableIterator);
var_dump(new ArrayIterator([]) instanceof ArrayAccess);
var_dump(new ArrayObject([]) instanceof IteratorAggregate);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
        )
    );
}

/// Verifies that empty iterator foreach has no values.
#[test]
fn test_empty_iterator_foreach_has_no_values() {
    let out = compile_and_run(
        r#"<?php
echo "start:";
foreach (new EmptyIterator() as $k => $v) {
    echo "bad";
}
echo "end";
"#,
    );
    assert_eq!(out, "start:end");
}

/// Verifies that array iterator iterates associative keys and values.
#[test]
fn test_array_iterator_iterates_associative_keys_and_values() {
    let out = compile_and_run(
        r#"<?php
$it = new ArrayIterator(["a" => 10, "b" => 20]);
foreach ($it as $k => $v) {
    echo $k;
    echo "=";
    echo $v;
    echo ";";
}
"#,
    );
    assert_eq!(out, "a=10;b=20;");
}

/// Verifies that array iterator count seek and current.
#[test]
fn test_array_iterator_count_seek_and_current() {
    let out = compile_and_run(
        r#"<?php
$it = new ArrayIterator(["x" => "first", "y" => "second"]);
echo count($it);
echo ":";
$it->seek(1);
echo $it->key();
echo "=";
echo $it->current();
"#,
    );
    assert_eq!(out, "2:y=second");
}

/// Verifies that array iterator array access and mutation.
#[test]
fn test_array_iterator_array_access_and_mutation() {
    let out = compile_and_run(
        r#"<?php
$it = new ArrayIterator(["a" => 1]);
echo $it["a"];
echo ":";
var_dump($it->offsetExists("b"));
$it["b"] = 2;
$it[] = 3;
foreach ($it as $k => $v) {
    echo $k;
    echo "=";
    echo $v;
    echo ";";
}
"#,
    );
    // php appends at the next free INTEGER key: 0 when every key is a string.
    assert_eq!(out, "1:bool(false)\na=1;b=2;0=3;");
}

/// Verifies that array object returns array iterator.
#[test]
fn test_array_object_returns_array_iterator() {
    let out = compile_and_run(
        r#"<?php
$obj = new ArrayObject(["left" => 4, "right" => 5]);
echo count($obj);
echo ":";
foreach ($obj as $k => $v) {
    echo $k;
    echo "=";
    echo $v;
    echo ";";
}
"#,
    );
    assert_eq!(out, "2:left=4;right=5;");
}

/// Verifies that array iterator get array copy preserves keys.
#[test]
fn test_array_iterator_get_array_copy_preserves_keys() {
    let out = compile_and_run(
        r#"<?php
$it = new ArrayIterator(["a" => 1]);
$it["b"] = 2;
$copy = $it->getArrayCopy();
foreach ($copy as $k => $v) {
    echo $k;
    echo "=";
    echo $v;
    echo ";";
}
"#,
    );
    assert_eq!(out, "a=1;b=2;");
}

/// Verifies the SPL gate opens for `unserialize`, whose class name lives in the DATA.
///
/// A valid serialized `SplFixedArray` came back as `__PHP_Incomplete_Class` because no static walk
/// can read the name inside the payload — and adding an unrelated `class_exists("SplFixedArray")`
/// to the program made the same payload work, which is the signature of a gate closing on a
/// reference it cannot see. The date/time gate already treated `unserialize` this way.
#[test]
fn test_spl_registers_for_unserialize() {
    let out = compile_and_run(
        r#"<?php
$o = unserialize('O:13:"SplFixedArray":2:{i:0;i:7;i:1;i:9;}');
echo get_class($o), ":", $o[0], $o[1];
"#,
    );
    assert_eq!(out, "SplFixedArray:79");
}

/// `WeakMap` stores values by object IDENTITY and reports its size.
///
/// The map is array-backed (elephc has no weak references), so this pins the observable
/// contract the curl audit's `curl_multi_get_handles` fixture relies on: two distinct keys
/// hold two entries, re-storing a key replaces in place, and `unset` removes it.
#[test]
fn test_weakmap_stores_by_object_identity() {
    let out = compile_and_run(
        r#"<?php
class K {
    public int $n;
    public function __construct(int $n) { $this->n = $n; }
}
$m = new WeakMap();
$a = new K(1);
$b = new K(2);
$m[$a] = "x";
$m[$b] = "y";
echo $m[$a], $m[$b], ":", count($m), ":";
echo isset($m[$a]) ? "y" : "n", isset($m[$b]) ? "y" : "n", ":";
$m[$a] = "z";
echo $m[$a], ":", count($m), ":";
unset($m[$a]);
echo count($m), ":", isset($m[$a]) ? "y" : "n", ":", $m[$b];
"#,
    );
    assert_eq!(out, "xy:2:yy:z:2:1:n:y");
}

/// Verifies the helper `ArrayObject::getIterator()` uses to make its iterator follow the object
/// (`__elephcFollow` and the protected `source` it fills) is invisible to PHP introspection:
/// `print_r`, `var_dump`, `var_export`, `(array)`, `get_object_vars()`, `get_class_methods()`,
/// reflection and `method_exists()`/`property_exists()` never name it, while the iterator still
/// follows an element added before iteration.
#[test]
fn test_array_iterator_follow_helper_is_hidden() {
    let out = compile_and_run(
        r#"<?php
$ao = new ArrayObject([1, 2]);
$it = $ao->getIterator();
$ao[] = 3;
ob_start();
print_r($it); var_dump($it); var_export($it); var_dump((array) $it, get_object_vars($it), get_class_methods($it));
$r = new ReflectionClass($it);
foreach ($r->getMethods() as $m) { echo $m->name, ","; }
foreach ($r->getProperties() as $p) { echo $p->name, ","; }
$dump = ob_get_clean();
echo stripos($dump, 'elephc') === false ? 'no-helper' : 'LEAK', ' ';
echo stripos($dump, 'source') === false ? 'no-source' : 'LEAK', ' ';
echo method_exists($it, '__elephcFollow') ? 'LEAK' : 'ok', ' ';
echo property_exists($it, 'source') ? 'LEAK' : 'ok', ' ';
foreach ($it as $v) { echo $v; }
"#,
    );
    assert_eq!(out, "no-helper no-source ok ok 123");
}
