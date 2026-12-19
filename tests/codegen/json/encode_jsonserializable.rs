//! Purpose:
//! Provides JsonSerializable encode dispatch tests.
//! Exercises the JSON implementation through end-to-end PHP compilation and execution.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through the JSON codegen test module.
//!
//! Key details:
//! - Implementing classes must call jsonSerialize() before recursive encoding.

use super::*;

/// Verifies json_encode dispatches through jsonSerialize() when a class implements
/// JsonSerializable, returning the string value from jsonSerialize().
#[test]
fn test_jsonserialize_dispatched_for_string_return() {
    let out = compile_and_run(
        r#"<?php
class Custom implements JsonSerializable {
    public string $hidden = "no";
    public function jsonSerialize(): mixed { return "served"; }
}
echo json_encode(new Custom());
"#,
    );
    assert_eq!(out, r#""served""#);
}

/// Verifies json_encode dispatches through jsonSerialize() and returns the int value.
#[test]
fn test_jsonserialize_dispatched_for_int_return() {
    let out = compile_and_run(
        r#"<?php
class Wrapped implements JsonSerializable {
    public string $public = "ignored";
    public function jsonSerialize(): mixed { return 42; }
}
echo json_encode(new Wrapped());
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies json_encode dispatches through jsonSerialize() returning an assoc array.
#[test]
fn test_jsonserialize_dispatched_for_assoc_return() {
    let out = compile_and_run(
        r#"<?php
class Custom implements JsonSerializable {
    public string $hidden = "no";
    public function jsonSerialize(): mixed {
        return ["public" => 1, "from_jsonSerialize" => true];
    }
}
echo json_encode(new Custom());
"#,
    );
    assert_eq!(out, r#"{"public":1,"from_jsonSerialize":true}"#);
}

/// Verifies jsonSerialize result is encoded when the implementing object is inside an array.
#[test]
fn test_jsonserialize_dispatched_inside_array() {
    let out = compile_and_run(
        r#"<?php
class Box implements JsonSerializable {
    public int $value;
    public function __construct(int $v) { $this->value = $v; }
    public function jsonSerialize(): mixed { return $this->value * 10; }
}
echo json_encode([new Box(1), new Box(2), new Box(3)]);
"#,
    );
    assert_eq!(out, "[10,20,30]");
}

/// Verifies jsonSerialize result is encoded when the implementing object is inside an assoc array.
#[test]
fn test_jsonserialize_dispatched_inside_assoc() {
    let out = compile_and_run(
        r#"<?php
class Tag implements JsonSerializable {
    public string $name;
    public function __construct(string $n) { $this->name = $n; }
    public function jsonSerialize(): mixed { return strtoupper($this->name); }
}
echo json_encode(["a" => new Tag("hi"), "b" => new Tag("world")]);
"#,
    );
    assert_eq!(out, r#"{"a":"HI","b":"WORLD"}"#);
}

/// Verifies a nested json_encode call inside jsonSerialize does not clobber the outer
/// JSON_PRETTY_PRINT flag; the encoder state must be preserved across recursive calls.
#[test]
fn test_jsonserialize_nested_json_encode_does_not_clobber_pretty_flags() {
    let out = compile_and_run(
        r#"<?php
class Bad implements JsonSerializable {
    public function jsonSerialize(): mixed {
        json_encode([1, 2], 0);
        return ["inner" => [3, 4]];
    }
}
echo json_encode(new Bad(), JSON_PRETTY_PRINT);
"#,
    );
    assert_eq!(out, "{\n    \"inner\": [\n        3,\n        4\n    ]\n}");
}

/// Verifies a failing json_encode inside jsonSerialize does not poison the outer result;
/// the outer json_encode must succeed and report no error.
#[test]
fn test_jsonserialize_nested_json_encode_error_does_not_poison_outer_result() {
    let out = compile_and_run(
        r#"<?php
class Noisy implements JsonSerializable {
    public function jsonSerialize(): mixed {
        json_encode(INF);
        return ["ok" => 1];
    }
}
echo json_encode(new Noisy()) . "\n" . json_last_error();
"#,
    );
    assert_eq!(out, "{\"ok\":1}\n0");
}

/// Verifies dropping the last reference to the encoded object inside jsonSerialize()
/// still encodes the returned value and leaves the heap balanced.
#[test]
fn test_jsonserialize_can_drop_the_last_receiver_reference() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class DroppingBar implements JsonSerializable {
    public function jsonSerialize(): mixed {
        global $ref;
        $ref = null;
        return ['k' => 1];
    }
}
$arr = [new DroppingBar];
$ref = &$arr[0];
echo json_encode($arr), '|';
unset($arr, $ref);
echo 'survived';
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r#"[{"k":1}]|survived"#, "{}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Verifies a class that does NOT implement JsonSerializable walks public properties
/// and does NOT invoke any jsonSerialize method.
#[test]
fn test_class_without_jsonserializable_walks_public_props() {
    // Sanity test: a class that does NOT implement JsonSerializable should
    // emit its public properties verbatim, not call any jsonSerialize stub.
    let out = compile_and_run(
        r#"<?php
class Plain {
    public int $a = 1;
    public function jsonSerialize(): mixed { return "should-not-fire"; }
}
echo json_encode(new Plain());
"#,
    );
    assert_eq!(out, r#"{"a":1}"#);
}

/// Verifies a jsonSerialize() that returns $this on a PLAIN (non-enum) class
/// walks the public properties once instead of recursing into the serializer
/// until the stack overflows (php-src semantics, #2968). A serializer returning
/// a DISTINCT object still encodes that object recursively.
#[test]
fn test_jsonserialize_plain_class_self_return_walks_public_props() {
    let source = r#"<?php
class PlainSelf implements JsonSerializable {
    public int $x = 1;
    public function jsonSerialize(): mixed { return $this; }
}
class PlainOther { public int $z = 2; }
class PlainDistinct implements JsonSerializable {
    public function jsonSerialize(): mixed { return new PlainOther(); }
}
echo json_encode(new PlainSelf()) . "\n";
echo json_encode(new PlainDistinct()) . "\n";
echo json_encode([new PlainSelf()]) . "\n";
"#;
    let expected = "{\"x\":1}\n{\"z\":2}\n[{\"x\":1}]\n";
    let run = || {
        assert_eq!(compile_and_run(source), expected);
        let debug = compile_and_run_with_heap_debug(source);
        assert!(debug.success, "{}", debug.stderr);
        assert_eq!(debug.stdout, expected);
        assert!(
            debug.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            debug.stderr
        );
    };
    run();
    without_ir_opt(run);
}

/// Verifies the call-frame retain and returned box keep a self-returned receiver
/// alive when jsonSerialize() drops the last external reference, without leaking.
#[test]
fn test_jsonserialize_self_return_keeps_receiver_alive_after_external_release() {
    let source = r#"<?php
class DroppingSelf implements JsonSerializable {
    public int $x = 1;
    public function jsonSerialize(): mixed {
        global $s;
        $s = null;
        return $this;
    }
}
$s = new DroppingSelf();
echo json_encode($s), '|';
echo 'survived';
"#;
    let run = || {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, r#"{"x":1}|survived"#, "{}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    };
    run();
    without_ir_opt(run);
}

/// Verifies a distinct return releases the call-frame receiver at method return,
/// matching PHP's destructor timing without leaking the receiver or result box.
#[test]
fn test_jsonserialize_distinct_return_releases_call_frame_receiver() {
    let source = r#"<?php
class DistinctDrop implements JsonSerializable {
    public function jsonSerialize(): mixed {
        global $distinct;
        $distinct = null;
        return 42;
    }
    public function __destruct() { echo "distinct-destruct\n"; }
}
$distinct = new DistinctDrop();
echo json_encode($distinct), "\n";
"#;
    let expected = "distinct-destruct\n42\n";
    let run = || {
        assert_eq!(compile_and_run(source), expected);
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "{}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    };
    run();
    without_ir_opt(run);
}

/// Verifies a destructor runs after the property walk without letting its nested
/// json_encode call overwrite the outer result, concat offset, or JSON error state.
#[test]
fn test_jsonserialize_self_return_preserves_output_across_destructor() {
    let source = r#"<?php
class NestedSerializer implements JsonSerializable {
    public function jsonSerialize(): mixed { return ['nested' => true]; }
}
class DestructingSelf implements JsonSerializable {
    public int $x = 1;
    public function jsonSerialize(): mixed {
        global $s;
        $s = null;
        return $this;
    }
    public function __destruct() {
        echo 'D';
        json_encode(INF);
        json_encode(new NestedSerializer(), JSON_PRETTY_PRINT);
    }
}
$s = new DestructingSelf();
echo json_encode($s), '|', json_last_error_msg(), "\n";
echo "survived\n";
"#;
    let expected = "D{\"x\":1}|No error\nsurvived\n";
    let run = || {
        assert_eq!(compile_and_run(source), expected);
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "{}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    };
    run();
    without_ir_opt(run);
}

/// Verifies retained result owners and scratch preservation copies are released
/// when a serializer throws with empty/non-empty prefixes, property encoding or
/// JSON error handling fails, or a destructor throws.
#[test]
fn test_jsonserialize_self_return_releases_owner_on_exception() {
    let source = r#"<?php
class ThrowingSerializerPrefix implements JsonSerializable {
    public function jsonSerialize(): mixed {
        throw new RuntimeException('serializer-prefix');
    }
}
try {
    json_encode(new ThrowingSerializerPrefix());
} catch (RuntimeException $e) {
    echo "empty-caught\n";
}
try {
    json_encode([new ThrowingSerializerPrefix()]);
} catch (RuntimeException $e) {
    echo "prefix-caught\n";
}
class ThrowingChild implements JsonSerializable {
    public function jsonSerialize(): mixed {
        throw new RuntimeException('boom');
    }
}
class SelfWithChild implements JsonSerializable {
    public ThrowingChild $child;
    public function jsonSerialize(): mixed { return $this; }
}
$s = new SelfWithChild();
$s->child = new ThrowingChild();
try {
    json_encode($s);
} catch (RuntimeException $e) {
    echo "caught\n";
}
unset($s);
class InfSelf implements JsonSerializable {
    public float $bad = INF;
    public function jsonSerialize(): mixed { return $this; }
}
try {
    json_encode(new InfSelf(), JSON_THROW_ON_ERROR);
} catch (JsonException $e) {
    echo "inf-caught\n";
}
class ThrowingDestructorSelf implements JsonSerializable {
    public int $x = 1;
    public function jsonSerialize(): mixed {
        global $d;
        $d = null;
        return $this;
    }
    public function __destruct() {
        throw new RuntimeException('destructor');
    }
}
$d = new ThrowingDestructorSelf();
try {
    json_encode($d);
} catch (RuntimeException $e) {
    echo "destructor-caught\n";
}
unset($d);
class DistinctThrowingDestructor implements JsonSerializable {
    public function jsonSerialize(): mixed {
        global $dd;
        $dd = null;
        return 42;
    }
    public function __destruct() {
        throw new RuntimeException('distinct-destructor');
    }
}
$dd = new DistinctThrowingDestructor();
try {
    json_encode($dd);
} catch (RuntimeException $e) {
    echo "distinct-caught\n";
}
echo "after-distinct\n";
echo json_encode('after'), "\n";
echo "done\n";
"#;
    let run = || {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(
            out.stdout,
            "empty-caught\nprefix-caught\ncaught\ninf-caught\ndestructor-caught\ndistinct-caught\nafter-distinct\n\"after\"\ndone\n",
            "{}",
            out.stderr
        );
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    };
    run();
    without_ir_opt(run);
}

/// Verifies self-return cleanup for empty objects and for a large scratch-backed
/// output buffer before the receiver destructor runs. The default 8 MiB test arena
/// keeps this 100000-byte case in scratch; it is not heap-growth coverage.
#[test]
fn test_jsonserialize_self_return_handles_empty_and_large_scratch_objects() {
    let source = r#"<?php
class NoProps implements JsonSerializable {
    public function jsonSerialize(): mixed { return $this; }
}
class NoPropsDrop implements JsonSerializable {
    public function jsonSerialize(): mixed { global $g; $g = null; return $this; }
    public function __destruct() { echo "D2\n"; }
}
$g = new NoPropsDrop();
echo json_encode(new NoProps()), "|";
echo json_encode($g), "|";
echo "survived\n";
class Big implements JsonSerializable {
    public string $s;
    public function __construct() { $this->s = str_repeat("A", 100000); }
    public function jsonSerialize(): mixed { global $b; $b = null; return $this; }
    public function __destruct() { echo 'G'; json_encode('x'); echo 'H'; }
}
$b = new Big();
echo "len=" . strlen(json_encode($b)) . " err=" . json_last_error_msg() . "\n";
echo "survived\n";
"#;
    let expected = "{}|D2\n{}|survived\nGHlen=100008 err=No error\nsurvived\n";
    let run = || {
        assert_eq!(compile_and_run(source), expected);
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "{}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    };
    run();
    without_ir_opt(run);
}

/// Verifies a self-return destructor cannot clobber an outer pretty-print
/// array prefix, indentation state, or the following JSON error state.
#[test]
fn test_jsonserialize_self_return_preserves_pretty_array_prefix_across_destructor() {
    let source = r#"<?php
class PDrop implements JsonSerializable {
    public int $n = 5;
    public string $t = "hi";
    public function jsonSerialize(): mixed { global $p; $p = null; return $this; }
    public function __destruct() { echo 'P'; json_encode([1,2], JSON_PRETTY_PRINT); }
}
$p = new PDrop();
echo json_encode(["k" => $p], JSON_PRETTY_PRINT), "\n";
echo json_last_error_msg(), "\n";
echo "survived\n";
"#;
    let expected = concat!(
        "P{\n",
        "    \"k\": {\n",
        "        \"n\": 5,\n",
        "        \"t\": \"hi\"\n",
        "    }\n",
        "}\n",
        "No error\n",
        "survived\n",
    );
    let run = || {
        assert_eq!(compile_and_run(source), expected);
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "{}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    };
    run();
    without_ir_opt(run);
}
