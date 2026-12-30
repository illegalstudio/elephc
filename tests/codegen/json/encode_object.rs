//! Purpose:
//! Provides JSON object encoding tests.
//! Exercises the JSON implementation through end-to-end PHP compilation and execution.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through the JSON codegen test module.
//!
//! Key details:
//! - Object encoders must include public properties and skip non-public storage.

use super::*;

/// JSON follows native reference cells while preserving each property's declared value type.
#[test]
fn test_json_encode_native_reference_property_payloads() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class JsonReferenceProperties {
    public string $text = 'kept';
    public int $count = 2;
    public array $items = [3];
    public mixed $value = null;
    public function &textRef(): string { return $this->text; }
    public function &countRef(): int { return $this->count; }
    public function &itemsRef(): array { return $this->items; }
    public function &valueRef(): mixed { return $this->value; }
}
$object = new JsonReferenceProperties();
$text =& $object->textRef();
$count =& $object->countRef();
$items =& $object->itemsRef();
$value =& $object->valueRef();
echo json_encode($object), '|';
$text = 'changed';
$count = 4;
$items = [5];
$value = 'mixed';
echo json_encode($object), '|';
unset($text, $count, $items, $value, $object);
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"text\":\"kept\",\"count\":2,\"items\":[3],\"value\":null}|{\"text\":\"changed\",\"count\":4,\"items\":[5],\"value\":\"mixed\"}|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Removed reference cells and never-initialized typed slots produce no JSON keys or commas.
#[test]
fn test_json_encode_skips_uninitialized_and_detached_reference_properties() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class JsonAbsentReferenceProperties {
    public string $before;
    public string $kept = 'visible';
    public int $after;
    public ?int $nullable = null;
    public function &beforeRef(): string { return $this->before; }
}
class JsonAbsentReferenceOnly {
    public string $value = 'old';
    public function &valueRef(): string { return $this->value; }
}
$object = new JsonAbsentReferenceProperties();
$object->before = 'discarded';
$alias =& $object->beforeRef();
unset($object->before);
echo json_encode($object), '|', json_encode($object, JSON_PRETTY_PRINT), '|', $alias, '|';
$empty = new JsonAbsentReferenceOnly();
$emptyAlias =& $empty->valueRef();
unset($empty->value);
echo json_encode($empty), '|', json_encode($empty, JSON_PRETTY_PRINT), '|', $emptyAlias, '|';
unset($alias, $emptyAlias, $object, $empty);
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"kept\":\"visible\",\"nullable\":null}|{\n    \"kept\": \"visible\",\n    \"nullable\": null\n}|discarded|{}|{}|old|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an empty class encodes as {} with no public properties.
#[test]
fn test_json_encode_empty_object() {
    let out = compile_and_run(
        r#"<?php
class Empty1 {}
echo json_encode(new Empty1());
"#,
    );
    assert_eq!(out, "{}");
}

/// Verifies an object with a public int property encodes the property name and value.
#[test]
fn test_json_encode_object_int_property() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public int $value;
    public function __construct(int $v) { $this->value = $v; }
}
echo json_encode(new Counter(42));
"#,
    );
    assert_eq!(out, r#"{"value":42}"#);
}

/// Verifies an object with public string, int, and bool properties encodes all of them.
#[test]
fn test_json_encode_object_multiple_properties() {
    let out = compile_and_run(
        r#"<?php
class Item {
    public string $name;
    public int $qty;
    public bool $active;
    public function __construct(string $n, int $q, bool $a) {
        $this->name = $n; $this->qty = $q; $this->active = $a;
    }
}
echo json_encode(new Item("widget", 7, true));
"#,
    );
    assert_eq!(out, r#"{"name":"widget","qty":7,"active":true}"#);
}

/// Verifies a string property value with a newline escape encodes as \n inside the JSON string.
#[test]
fn test_json_encode_object_string_property_escaping() {
    let out = compile_and_run(
        r#"<?php
class Note {
    public string $text;
    public function __construct(string $t) { $this->text = $t; }
}
echo json_encode(new Note("line\nbreak"));
"#,
    );
    assert_eq!(out, r#"{"text":"line\nbreak"}"#);
}

/// Verifies private properties are excluded from JSON output; only public properties appear.
#[test]
fn test_json_encode_object_skips_private_properties() {
    let out = compile_and_run(
        r#"<?php
class Mixed1 {
    public string $visible = "yes";
    private string $hidden = "no";
}
echo json_encode(new Mixed1());
"#,
    );
    assert_eq!(out, r#"{"visible":"yes"}"#);
}

/// Verifies protected properties are excluded from JSON output; public properties appear.
#[test]
fn test_json_encode_object_skips_protected_properties() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public int $a = 1;
    protected int $b = 2;
    public int $c = 3;
}
echo json_encode(new Box());
"#,
    );
    assert_eq!(out, r#"{"a":1,"c":3}"#);
}

/// Verifies an object with float properties encodes them as JSON numbers.
#[test]
fn test_json_encode_object_with_float_property() {
    let out = compile_and_run(
        r#"<?php
class Vec2 { public float $x = 1.5; public float $y = 2.5; }
echo json_encode(new Vec2());
"#,
    );
    assert_eq!(out, r#"{"x":1.5,"y":2.5}"#);
}

/// Verifies nested objects (object-valued properties) encode recursively.
#[test]
fn test_json_encode_nested_objects() {
    let out = compile_and_run(
        r#"<?php
class Inner { public int $x = 5; }
class Outer {
    public Inner $inner;
    public string $tag;
    public function __construct() {
        $this->inner = new Inner();
        $this->tag = "T";
    }
}
echo json_encode(new Outer());
"#,
    );
    assert_eq!(out, r#"{"inner":{"x":5},"tag":"T"}"#);
}

/// Verifies an array of objects encodes each object via its public properties.
#[test]
fn test_json_encode_array_of_objects() {
    let out = compile_and_run(
        r#"<?php
class Row {
    public int $id;
    public string $name;
    public function __construct(int $i, string $n) {
        $this->id = $i; $this->name = $n;
    }
}
echo json_encode([new Row(1, "a"), new Row(2, "b")]);
"#,
    );
    assert_eq!(out, r#"[{"id":1,"name":"a"},{"id":2,"name":"b"}]"#);
}

/// Verifies an assoc array with object values encodes each object's public properties.
#[test]
fn test_json_encode_assoc_with_object_values() {
    let out = compile_and_run(
        r#"<?php
class Item { public int $n = 5; public string $s = "hi"; }
$h = ["a" => new Item(), "b" => new Item()];
echo json_encode($h);
"#,
    );
    assert_eq!(out, r#"{"a":{"n":5,"s":"hi"},"b":{"n":5,"s":"hi"}}"#);
}

/// An untyped property whose compile-time type is widened to a container by a method assignment
/// still holds null before the method runs: the encoder must emit JSON null, not dereference
/// the null payload (regression test for the segfault in #3345).
#[test]
fn test_json_encode_untyped_null_property_widened_to_container_by_method() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class A {
    public $any;
    public function fill(): void { $this->any = [1, 2]; }
    public function fillAssoc(): void { $this->any = ["k" => 1]; }
    public function fillObject(): void { $this->any = new stdClass(); }
    public function fillMixed(mixed $n): void { $this->any = [$n]; }
}
$a = new A();
echo json_encode($a), '|';
$a->fill();
echo json_encode($a), '|';
$b = new A();
echo json_encode($b), '|';
$c = new A();
$c->fillMixed(null);
echo json_encode($c), '|';
$d = new A();
echo json_encode(["outer" => $d]), "\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "{\"any\":null}|{\"any\":[1,2]}|{\"any\":null}|{\"any\":[null]}|{\"outer\":{\"any\":null}}\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
