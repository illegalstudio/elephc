//! Purpose:
//! Provides JSON encoder recursion-detection tests for arrays, objects, and JsonSerializable returns.
//! Exercises PHP-equivalent JSON_ERROR_RECURSION state, partial output, and throw behavior.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through the JSON codegen test module.
//!
//! Key details:
//! - Every expected string is real `php -n` 8.5 output.
//! - Cycles are built with PHP references for arrays and direct property assignment for objects.

use super::*;

/// Verifies cyclic arrays and objects report JSON_ERROR_RECURSION, emit partial null placeholders,
/// suppress throws under JSON_PARTIAL_OUTPUT_ON_ERROR, and leave shared non-cyclic values encodable.
#[test]
fn test_json_encode_cycle_detection_and_error_state() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a['self'] = &$a;
var_dump(json_encode($a), json_last_error(), json_last_error_msg());
var_dump(json_encode($a, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error(), json_last_error_msg());
var_dump(json_encode($a, JSON_PARTIAL_OUTPUT_ON_ERROR | JSON_THROW_ON_ERROR), json_last_error());
try { json_encode($a, JSON_THROW_ON_ERROR); echo "no throw\n"; }
catch (JsonException $e) { echo $e->getCode(), ':', $e->getMessage(), "\n"; }
var_dump(json_encode(["ok" => 1]), json_last_error());

$c = [];
$c[0] = &$c;
var_dump(json_encode($c), json_last_error());
var_dump(json_encode($c, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error());

$x = [1, 2];
var_dump(json_encode([$x, $x]));

class O { public $a; public $b = 2; }
$o = new O(); $o->a = $o;
var_dump(json_encode($o), json_last_error());
var_dump(json_encode($o, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error());

$shared = new O(); $shared->a = 5;
var_dump(json_encode([$shared, $shared]));

$s = new stdClass(); $s->self = $s;
var_dump(json_encode($s), json_last_error());
var_dump(json_encode($s, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error());

class Wrap { public $arr; }
$w = new Wrap(); $w->arr = ['self' => $w];
var_dump(json_encode($w, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error());
"#,
    );
    let expected = concat!(
        "bool(false)\nint(6)\nstring(18) \"Recursion detected\"\n",
        "string(13) \"{\"self\":null}\"\nint(6)\nstring(18) \"Recursion detected\"\n",
        "string(13) \"{\"self\":null}\"\nint(6)\n",
        "6:Recursion detected\n",
        "string(8) \"{\"ok\":1}\"\nint(0)\n",
        "bool(false)\nint(6)\n",
        "string(6) \"[null]\"\nint(6)\n",
        "string(13) \"[[1,2],[1,2]]\"\n",
        "bool(false)\nint(6)\n",
        "string(16) \"{\"a\":null,\"b\":2}\"\nint(6)\n",
        "string(29) \"[{\"a\":5,\"b\":2},{\"a\":5,\"b\":2}]\"\n",
        "bool(false)\nint(6)\n",
        "string(13) \"{\"self\":null}\"\nint(6)\n",
        "string(21) \"{\"arr\":{\"self\":null}}\"\nint(6)\n",
    );
    assert_eq!(out, expected);
}

/// Verifies JsonSerializable self returns walk public properties once, nested json_encode calls
/// preserve the active guard chain, and serializer-returned cycles report recursion.
#[test]
fn test_json_encode_jsonserializable_self_return_and_cycle_guard() {
    let out = compile_and_run(
        r#"<?php
class J implements JsonSerializable {
    public $x = 1;
    public $y = 2;
    public function jsonSerialize(): mixed {
        json_encode(["inner" => 3]);
        return $this;
    }
}
$j = new J();
var_dump(json_encode($j), json_last_error(), json_last_error_msg());
var_dump(json_encode([$j, $j]), json_last_error());

class S implements JsonSerializable {
    public function jsonSerialize(): mixed { return ["self" => $this]; }
}
$s = new S();
var_dump(json_encode($s), json_last_error());
var_dump(json_encode($s, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error());
try { json_encode($s, JSON_THROW_ON_ERROR); } catch (JsonException $e) { echo $e->getCode(), ':', $e->getMessage(), "\n"; }
var_dump(json_encode(["ok" => 2]), json_last_error());

#[AllowDynamicProperties]
class D { public $x = 1; }
$d = new D(); $d->self = $d;
var_dump(json_encode($d), json_last_error());
var_dump(json_encode($d, JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error());
"#,
    );
    let expected = concat!(
        "string(13) \"{\"x\":1,\"y\":2}\"\nint(0)\nstring(8) \"No error\"\n",
        "string(29) \"[{\"x\":1,\"y\":2},{\"x\":1,\"y\":2}]\"\nint(0)\n",
        "bool(false)\nint(6)\n",
        "string(13) \"{\"self\":null}\"\nint(6)\n",
        "6:Recursion detected\n",
        "string(8) \"{\"ok\":2}\"\nint(0)\n",
        "bool(false)\nint(6)\n",
        "string(19) \"{\"x\":1,\"self\":null}\"\nint(6)\n",
    );
    assert_eq!(out, expected);
}

/// Verifies recursion detection through boxed `mixed` values and a mutual array/object cycle,
/// preserving PHP's error state, message and partial-output placeholder.
#[test]
fn test_json_encode_reports_recursion_through_mixed_and_mutual_cycles() {
    let out = compile_and_run(
        r#"<?php
function jsonBoxedValue(mixed $value): mixed { return $value; }
$a = [];
$a['self'] = &$a;
echo json_encode(jsonBoxedValue($a)), '|', json_last_error(), '|', json_last_error_msg(), "\n";
echo json_encode(['wrapped' => jsonBoxedValue($a)]), '|', json_last_error(), "\n";
echo json_encode(jsonBoxedValue($a), JSON_PARTIAL_OUTPUT_ON_ERROR), '|', json_last_error(), "\n";
$list = [];
$node = new stdClass();
$node->list = &$list;
$list[] = $node;
echo json_encode($list), '|', json_last_error(), '|', json_last_error_msg(), "\n";
echo json_encode($list, JSON_PARTIAL_OUTPUT_ON_ERROR), '|', json_last_error(), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "|6|Recursion detected\n",
            "|6\n",
            "{\"self\":null}|6\n",
            "|6|Recursion detected\n",
            "[{\"list\":null}]|6\n",
        )
    );
}
