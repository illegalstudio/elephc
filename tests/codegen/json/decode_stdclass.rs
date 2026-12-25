//! Purpose:
//! Provides json_decode stdClass behavior tests.
//! Exercises the JSON implementation through end-to-end PHP compilation and execution.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through the JSON codegen test module.
//!
//! Key details:
//! - Default object decoding must expose dynamic properties and assoc=true must keep arrays.

use crate::support::*;

/// Verifies json_decode("{}") returns an object type (stdClass) by default.
#[test]
fn test_json_decode_default_returns_stdclass() {
    let out = compile_and_run(r#"<?php echo gettype(json_decode("{}"));"#);
    assert_eq!(out, "object");
}

/// Verifies json_decode("{}", false) explicitly returns an object type (stdClass).
#[test]
fn test_json_decode_explicit_false_returns_stdclass() {
    let out = compile_and_run(r#"<?php echo gettype(json_decode("{}", false));"#);
    assert_eq!(out, "object");
}

/// Verifies json_decode("{}", null) returns object type (PHP: null ≡ false → stdClass).
#[test]
fn test_json_decode_explicit_null_returns_stdclass() {
    // PHP semantics: $associative=null is equivalent to false → stdClass.
    let out = compile_and_run(r#"<?php echo gettype(json_decode("{}", null));"#);
    assert_eq!(out, "object");
}

/// Verifies json_decode("{}", true) returns an array type.
#[test]
fn test_json_decode_assoc_true_returns_array() {
    let out = compile_and_run(r#"<?php echo gettype(json_decode("{}", true));"#);
    assert_eq!(out, "array");
}

/// Verifies a stdClass property read from json_decode returns the expected string value.
#[test]
fn test_json_decode_stdclass_property_read() {
    let out = compile_and_run(
        r#"<?php $o = json_decode("{\"name\":\"Alice\"}"); echo $o->name;"#,
    );
    assert_eq!(out, "Alice");
}

/// Verifies a stdClass property holding an integer is readable and returns the integer value.
#[test]
fn test_json_decode_stdclass_int_property() {
    let out = compile_and_run(
        r#"<?php $o = json_decode("{\"age\":30}"); echo $o->age;"#,
    );
    assert_eq!(out, "30");
}

/// Verifies reading a non-existent property on stdClass returns NULL (not an error).
#[test]
fn test_json_decode_stdclass_missing_property_is_null() {
    let out = compile_and_run(
        r#"<?php $o = json_decode("{\"a\":1}"); echo gettype($o->missing);"#,
    );
    assert_eq!(out, "NULL");
}

/// Verifies stdClass decoded from JSON round-trips through json_encode back to JSON.
#[test]
fn test_json_decode_stdclass_round_trip() {
    let out = compile_and_run(
        r#"<?php echo json_encode(json_decode("{\"a\":1,\"b\":2}"));"#,
    );
    assert_eq!(out, r#"{"a":1,"b":2}"#);
}

/// Verifies chained property access ($o->outer->inner) works on nested stdClass.
#[test]
fn test_json_decode_nested_stdclass() {
    let out = compile_and_run(
        r#"<?php
            $payload = "{\"outer\": {\"inner\": \"value\"}}";
            $o = json_decode($payload);
            echo $o->outer->inner;
        "#,
    );
    assert_eq!(out, "value");
}

/// Verifies a freshly new'd stdClass round-trips through json_encode as {}.
#[test]
fn test_new_stdclass_is_empty_object() {
    // A freshly-`new`'d stdClass round-trips through json_encode as {}.
    let out = compile_and_run(
        r#"<?php $o = new stdClass(); echo json_encode($o);"#,
    );
    assert_eq!(out, "{}");
}

/// Verifies dynamic property writes on a new stdClass are observable via reads.
#[test]
fn test_new_stdclass_dynamic_property_writes() {
    let out = compile_and_run(
        r#"<?php
            $o = new stdClass();
            $o->name = "Alice";
            $o->age = 30;
            echo $o->name . " " . $o->age;
        "#,
    );
    assert_eq!(out, "Alice 30");
}

/// Verifies overwriting an existing property keeps the latest value.
#[test]
fn test_new_stdclass_overwrite_property() {
    let out = compile_and_run(
        r#"<?php
            $o = new stdClass();
            $o->x = 1;
            $o->x = 99;
            echo $o->x;
        "#,
    );
    assert_eq!(out, "99");
}

/// Verifies a stdClass with mixed-type properties round-trips through json_encode.
#[test]
fn test_new_stdclass_round_trip_through_json() {
    let out = compile_and_run(
        r#"<?php
            $o = new stdClass();
            $o->a = 1;
            $o->b = "two";
            $o->c = true;
            echo json_encode($o);
        "#,
    );
    // Property iteration order is the hash insertion order.
    assert_eq!(out, r#"{"a":1,"b":"two","c":true}"#);
}

/// Verifies a new stdClass instance is an instanceof stdClass.
#[test]
fn test_stdclass_instanceof_stdclass() {
    let out = compile_and_run(
        r#"<?php
            $o = new stdClass();
            echo ($o instanceof stdClass) ? "yes" : "no";
        "#,
    );
    assert_eq!(out, "yes");
}

/// Verifies a stdClass decoded from JSON is an instanceof stdClass.
#[test]
fn test_json_decode_stdclass_passes_instanceof() {
    let out = compile_and_run(
        r#"<?php
            $o = json_decode("{\"x\":1}");
            echo ($o instanceof stdClass) ? "yes" : "no";
        "#,
    );
    assert_eq!(out, "yes");
}

/// Verifies stdClass property access returns Mixed; gettype reports the underlying runtime type
/// (integer for ints, string for strings).
#[test]
fn test_json_decode_stdclass_property_is_mixed() {
    // Reading a property on stdClass returns Mixed, so gettype reflects
    // the underlying runtime type — ints stay "integer", strings stay "string".
    let out = compile_and_run(
        r#"<?php
            $o = json_decode("{\"n\":42,\"s\":\"hi\"}");
            echo gettype($o->n) . "," . gettype($o->s);
        "#,
    );
    assert_eq!(out, "integer,string");
}

/// Verifies a stdClass property decoded as an array is observable as array type.
#[test]
fn test_json_decode_stdclass_array_property() {
    let out = compile_and_run(
        r#"<?php
            $o = json_decode("{\"items\":[1,2,3]}");
            echo gettype($o->items);
        "#,
    );
    assert_eq!(out, "array");
}

/// Verifies chained access through an array inside an object ($obj->users[0]->name) works,
/// and that mutating a nested array element is reflected in the re-encoded JSON.
#[test]
fn test_json_decode_nested_stdclass_array_assignment() {
    let out = compile_and_run(
        r#"<?php
            $obj = json_decode("{\"users\":[{\"name\":\"Ada\",\"tags\":[\"x\",\"y\"]}]}");
            echo $obj->users[0]->name;
            echo "\n";
            $obj->users[0]->tags[1] = "changed";
            echo json_encode($obj);
            echo "\n";
        "#,
    );
    assert_eq!(
        out,
        "Ada\n{\"users\":[{\"name\":\"Ada\",\"tags\":[\"x\",\"changed\"]}]}\n"
    );
}

/// Verifies an array of JSON objects is decoded as an array (not a single stdClass).
#[test]
fn test_json_decode_stdclass_in_array() {
    let out = compile_and_run(
        r#"<?php
            $o = json_decode("[{\"x\":1},{\"x\":2}]");
            echo gettype($o);
        "#,
    );
    assert_eq!(out, "array");
}

/// Verifies an object with a null value round-trips through encode/decode correctly.
#[test]
fn test_json_decode_stdclass_with_null_value() {
    let out = compile_and_run(
        r#"<?php echo json_encode(json_decode("{\"a\":null}"));"#,
    );
    assert_eq!(out, r#"{"a":null}"#);
}

/// Verifies an object with a boolean value round-trips through encode/decode correctly.
#[test]
fn test_json_decode_stdclass_with_bool_value() {
    let out = compile_and_run(
        r#"<?php echo json_encode(json_decode("{\"a\":true}"));"#,
    );
    assert_eq!(out, r#"{"a":true}"#);
}

/// php allocates the outer decoded object before its members, so nested objects take later
/// handles: `{"b":{"c":2}}` decodes to `#1` outside and `#2` inside.
#[test]
fn test_json_decode_nested_objects_get_handles_in_php_order() {
    let out = compile_and_run(
        r#"<?php
$o = json_decode('{"a":1,"b":{"c":2},"d":[{"e":1}]}');
var_dump($o);
"#,
    );
    assert_eq!(
        out,
        "object(stdClass)#1 (3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  object(stdClass)#2 (1) {\n    [\"c\"]=>\n    int(2)\n  }\n  [\"d\"]=>\n  array(1) {\n    [0]=>\n    object(stdClass)#3 (1) {\n      [\"e\"]=>\n      int(1)\n    }\n  }\n}\n"
    );
}

/// `foreach ($decoded as $k => $v)` visits a decoded object's properties, and the by-reference
/// form writes through to them (json-schema's `SchemaStorage::expandRefs`).
#[test]
fn test_foreach_over_decoded_object_by_value_and_by_reference() {
    let out = compile_and_run(
        r#"<?php
$o = json_decode('{"a":1,"b":{"c":2}}');
foreach ($o as $k => $v) { echo $k, ","; }
foreach ($o as $k => &$m) { if (is_int($m)) { $m = $m * 10; } }
unset($m);
var_dump($o);
function bump($x) { foreach ($x as $k => &$m) { if (is_int($m)) { $m = $m + 1; } } }
bump($o);
echo $o->a, "\n";
$empty = json_decode('{}');
foreach ($empty as $k => &$m) { echo "never"; }
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        "a,b,object(stdClass)#1 (2) {\n  [\"a\"]=>\n  int(10)\n  [\"b\"]=>\n  object(stdClass)#2 (1) {\n    [\"c\"]=>\n    int(2)\n  }\n}\n11\ndone\n"
    );
}

/// Mirrors json-schema's `SchemaStorage::expandRefs`: an untyped by-reference parameter narrowed by
/// `is_object()`, `property_exists()` on it, and a by-reference `foreach` that recurses.
#[test]
fn test_foreach_narrowed_object_by_reference_with_property_exists() {
    let out = compile_and_run(
        r##"<?php
final class Store {
  public function expand(&$schema, array $stack = []): void {
    if (!is_object($schema)) {
      if (is_array($schema)) { foreach ($schema as &$member) { $this->expand($member, $stack); } }
      return;
    }
    if (property_exists($schema, '$ref') && is_string($schema->{'$ref'})) { $schema->{'$ref'} = 'resolved:' . $schema->{'$ref'}; }
    $parent = array_slice($stack, -1)[0] ?? '';
    foreach ($schema as $name => &$member) {
      if ($parent !== 'properties' && is_int($member)) { $member = $member + 100; }
      $this->expand($member, array_merge($stack, [$name]));
    }
  }
}
$s = json_decode('{"a":1,"b":{"$ref":"#/x","c":[2,{"d":3}]},"properties":{"p":4}}');
(new Store)->expand($s);
echo json_encode($s), "\n";
"##,
    );
    assert_eq!(
        out,
        "{\"a\":101,\"b\":{\"$ref\":\"resolved:#\\/x\",\"c\":[2,{\"d\":103}]},\"properties\":{\"p\":4}}\n"
    );
}

/// `property_exists()` on a boxed value answers per runtime class: declared (any visibility) and
/// dynamic properties of objects, false for a non-object that is not a class name.
#[test]
fn test_property_exists_on_mixed_values() {
    let out = compile_and_run(
        r#"<?php
class P { public $a = 1; private $d = 4; }
function hasA($o) { return property_exists($o, 'a') ? "y" : "n"; }
function hasD($o) { return property_exists($o, 'd') ? "y" : "n"; }
$std = json_decode('{"a":1}');
echo hasA($std), hasD($std), hasA(new P), hasD(new P);
"#,
    );
    assert_eq!(out, "ynyy");
}

/// A non-Traversable object is iterated over the properties visible from the calling scope: all
/// of them inside the class (and its subclasses' own private ones), only the public ones outside.
#[test]
fn test_foreach_user_class_object_visible_properties_by_scope() {
    let out = compile_and_run(
        r#"<?php
class P {
    public $a = 1; public $b = 2; protected $c = 3; private $d = 4;
    public function inside() { foreach ($this as $k => $v) { echo "in:$k=$v,"; } echo "\n"; }
}
class Q extends P {
    public $e = 5; private $f = 6;
    public function q() { foreach ($this as $k => $v) { echo "q:$k=$v,"; } echo "\n"; }
}
function outside(object $o) { foreach ($o as $k => $v) { echo "out:$k=$v,"; } echo "\n"; }
$p = new P; $q = new Q;
$p->inside();
$q->q();
foreach ($p as $k => $v) { echo "top:$k=$v,"; } echo "\n";
outside($p);
outside($q);
function viaIterator(object $o) { foreach ($o as $k => $v) { echo "it:$k=$v,"; } echo "\n"; }
viaIterator(new ArrayIterator([1, 2]));
"#,
    );
    assert_eq!(
        out,
        "in:a=1,in:b=2,in:c=3,in:d=4,\nq:a=1,q:b=2,q:c=3,q:e=5,q:f=6,\ntop:a=1,top:b=2,\nout:a=1,out:b=2,\nout:a=1,out:b=2,out:e=5,\nit:0=1,it:1=2,\n"
    );
}

/// A by-reference loop over an `object`-typed stdClass writes through to its properties.
#[test]
fn test_foreach_object_typed_stdclass_by_reference_writes_through() {
    let out = compile_and_run(
        r#"<?php
function bump(object $o) { foreach ($o as $k => &$m) { $m = $m + 1; } }
$o = new stdClass; $o->x = 1; $o->y = 2;
bump($o);
foreach ($o as $k => &$m) { $m = $m * 7; }
unset($m);
echo $o->x, ",", $o->y, "\n";
"#,
    );
    assert_eq!(out, "14,21\n");
}

/// A by-reference loop over an instance of a named user class iterates the properties visible from
/// the loop's scope by reference and writes every change back: typed declared properties (a value
/// of the wrong type is a `TypeError`, a numeric string is coerced), dynamic properties,
/// protected and private ones only inside the class, nested array writes, `continue`, `break`, an
/// exception thrown mid-loop, and `unset($value)` after the loop. Expectations are the php 8.5
/// output of the same script.
#[test]
fn test_foreach_by_reference_over_user_class_object_writes_back_visible_properties() {
    let out = compile_and_run(
        r##"<?php
#[AllowDynamicProperties]
class Point {
    public int $x = 1;
    public string $label = "p";
    public array $tags = ["a"];
    protected int $hidden = 7;
    private int $secret = 9;
    public $loose = 3;
    public function scale(int $by): void {
        foreach ($this as $name => &$value) {
            if (is_int($value)) {
                $value *= $by;
            }
        }
        unset($value);
    }
    public function show(): void {
        echo $this->x, ",", $this->hidden, ",", $this->secret, ",", var_export($this->loose, true), "\n";
    }
}

function outside(Point $p): void {
    foreach ($p as $name => &$value) {
        if (is_int($value)) {
            $value += 100;
        } elseif (is_string($value)) {
            $value .= "!";
        } elseif (is_array($value)) {
            $value[] = "z";
        }
    }
    unset($value);
}

$p = new Point();
$p->dynamic = 5;
outside($p);
var_dump($p);
$p->scale(2);
$p->show();

// break and continue publish the iteration that ran
$q = new Point();
foreach ($q as $name => &$value) {
    if ($name === "x") {
        $value = 42;
        continue;
    }
    if ($name === "label") {
        $value = "broke";
        break;
    }
}
unset($value);
echo $q->x, "|", $q->label, "|", json_encode($q->tags), "\n";

// an exception mid-loop keeps the written value
$r = new Point();
try {
    foreach ($r as $name => &$value) {
        if ($name === "x") {
            $value = 11;
            throw new RuntimeException("stop");
        }
    }
} catch (RuntimeException $e) {
    echo "caught ", $r->x, "\n";
}
unset($value);

// a wrong type written through the reference throws TypeError
$t = new Point();
try {
    foreach ($t as $name => &$value) {
        if ($name === "x") {
            $value = "not a number";
        }
    }
    echo "no error\n";
} catch (TypeError $e) {
    echo get_class($e), " x=", $t->x, "\n";
}
unset($value);

// a numeric string coerces like the typed property
$c = new Point();
foreach ($c as $name => &$value) {
    if ($name === "x") {
        $value = "15";
    }
}
unset($value);
var_dump($c->x);

// the key can be skipped and the loop body can be empty
$empty = new Point();
foreach ($empty as &$value) {
}
unset($value);
echo $empty->x, "\n";

// nested loops over two objects
$a = new Point();
$b = new Point();
foreach ($a as $ka => &$va) {
    if ($ka !== "x") {
        continue;
    }
    foreach ($b as $kb => &$vb) {
        if ($kb === "x") {
            $vb = $va + 5;
        }
    }
    unset($vb);
    $va = 50;
}
unset($va);
echo $a->x, ",", $b->x, "\n";
"##,
    );
    assert_eq!(
        out,
        "object(Point)#1 (7) {\n  [\"x\"]=>\n  int(101)\n  [\"label\"]=>\n  string(2) \"p!\"\n  [\"tags\"]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    string(1) \"z\"\n  }\n  [\"hidden\":protected]=>\n  int(7)\n  [\"secret\":\"Point\":private]=>\n  int(9)\n  [\"loose\"]=>\n  int(103)\n  [\"dynamic\"]=>\n  int(105)\n}\n202,14,18,206\n42|broke|[\"a\"]\ncaught 11\nTypeError x=1\nint(15)\n1\n50,6\n"
    );
}
