//! Purpose:
//! Regression tests for live property receivers during array_unshift argument evaluation.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` through the native codegen harness.
//!
//! Key details:
//! - PHP property references outlive their objects without delaying object destruction.
//! - Mutating arguments must preserve the current property value and COW aliases.
//! - Every program also asserts a clean heap summary.

use crate::support::{compile_and_run_with_heap_debug, elephc_cli_command, make_cli_test_dir};

/// Runs a PHP program under the heap debugger and asserts stdout plus a clean heap summary.
fn assert_heap_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A nested shift updates the live receiver while an earlier COW alias remains independent.
#[test]
fn test_property_receiver_observes_argument_mutation() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = []; }
$bag = new Bag;
$bag->items = [1, 2]; $copy = $bag->items;
array_unshift($bag->items, (int)array_shift($bag->items));
echo count($bag->items), "|", implode(",", $bag->items), "|", implode(",", $copy), "\n";
$local = [1, 2];
array_unshift($local, (int)array_shift($local));
echo implode(",", $local), "\n";
"#, "2|1,2|1,2\n1,2\n");
}

/// The temporary object dies before the following argument while its property cell survives.
#[test]
fn test_property_receiver_temporary_owner_destruction_order() {
    assert_heap_clean_output(r#"<?php
class Bag {
    public $items = [1, 2];
    public function __destruct() { echo "D:", implode(",", $this->items), ";"; }
}
function make() { echo "O;"; return new Bag; }
function value() { echo "A;"; return 3; }
array_unshift(make()->items, value());
echo "end\n";
"#, "O;D:1,2;A;end\n");
}

/// Argument rebinding cannot redirect the outer mutation to the replacement object.
#[test]
fn test_property_receiver_keeps_identity_when_owner_is_rebound() {
    assert_heap_clean_output(r#"<?php
class Bag {
    public $items = [1, 2]; public $name = "old";
    public function __construct($name, $items) { $this->name = $name; $this->items = $items; }
    public function __destruct() { echo "D:", $this->name, ":", implode(",", $this->items), ";"; }
}
function swap(&$object) {
    echo "S;"; $object = new Bag("new", [8, 9]); echo "s;"; return 3;
}
$bag = new Bag("old", [1, 2]);
array_unshift($bag->items, swap($bag));
echo "N:", implode(",", $bag->items), ";"; unset($bag); echo "end\n";
"#, "S;D:old:1,2;s;N:8,9;D:new:8,9;end\n");
}

/// A same-frame catch retires the hidden property-cell owner before entering the handler.
#[test]
fn test_property_receiver_argument_throw_retires_reference_owner() {
    assert_heap_clean_output(r#"<?php
class Payload { public function __destruct() { echo "V;"; } }
class Bag {
    public $items = [];
    public function __construct() { $this->items = [1, new Payload]; }
    public function __destruct() { echo "O;"; }
}
function make() { return new Bag; }
function fail(): int { echo "F;"; throw new Exception("failure"); }
try { array_unshift(make()->items, fail()); }
catch (Exception $error) { echo "C;"; unset($error); }
echo "end\n";
"#, "O;F;V;C;end\n");
}

/// Packed Mixed receivers own concrete prepended values independently of their argument slots.
#[test]
fn test_property_receiver_mixed_values_keep_owned_payloads() {
    assert_heap_clean_output(r#"<?php
class Payload {
    public int $id;
    public function __construct(int $id) { $this->id = $id; }
    public function __destruct() { echo "D", $this->id, ";"; }
}
class Bag { public $items = []; }
$bag = new Bag; $bag->items = [0, "old"]; $copy = $bag->items;
$value = new Payload(1);
array_unshift($bag->items, $value, "head", null); unset($value);
echo $bag->items[0]->id, ":", count($bag->items), ":", count($copy), "|";
unset($bag, $copy); echo "end\n";
"#, "1:5:2|D1;end\n");
}

/// An already boxed argument keeps its own owner after being retained into a Mixed receiver.
#[test]
fn test_property_receiver_boxed_value_keeps_owned_payload() {
    assert_heap_clean_output(r#"<?php
class Payload {
    public int $id;
    public function __construct(int $id) { $this->id = $id; }
    public function __destruct() { echo "D", $this->id, ";"; }
}
class Bag { public $items = []; }
function value(): mixed { return new Payload(2); }
$bag = new Bag; $bag->items = [0, "old"];
$value = value(); array_unshift($bag->items, $value); unset($value);
echo $bag->items[0]->id, ":", count($bag->items), "|";
unset($bag); echo "end\n";
"#, "2:3|D2;end\n");
}

/// A clone made before the call keeps its independent cell and shared array payload alive.
#[test]
fn test_property_receiver_clone_before_mutation() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = [1, 2]; }
$bag = new Bag; $copy = clone $bag;
array_unshift($bag->items, 3);
echo implode(",", $bag->items), "|", implode(",", $copy->items), "\n";
"#, "3,1,2|1,2\n");
}

/// Cloning during an argument shares the live reference until the outer call releases it.
#[test]
fn test_property_receiver_clone_during_argument() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = [1, 2]; }
function value(Bag $bag): int {
    $copy = clone $bag; array_shift($copy->items); return 3;
}
$bag = new Bag;
array_unshift($bag->items, value($bag));
echo implode(",", $bag->items), "\n";
$copy = clone $bag; array_shift($copy->items);
echo implode(",", $bag->items), "|", implode(",", $copy->items), "\n";
"#, "3,2\n3,2|2\n");
}

/// Static properties also reload the live receiver after nested argument mutation.
#[test]
fn test_static_property_receiver_observes_argument_mutation() {
    assert_heap_clean_output(r#"<?php
class Bag { public static $items = [1, 2]; }
array_unshift(Bag::$items, (int)array_shift(Bag::$items));
echo implode(",", Bag::$items), "\n";
"#, "1,2\n");
}

/// Dynamic receiver validation still happens after evaluating the remaining arguments.
#[test]
fn test_property_receiver_dynamic_type_error_preserves_argument_effects() {
    assert_heap_clean_output(r#"<?php
function value(): int { echo "V;"; return 3; }
function prepend(mixed &$items): void { array_unshift($items, value()); }
$items = 1;
try { prepend($items); } catch (TypeError $error) { echo "T;"; unset($error); }
echo $items, "\n";
"#, "V;T;1\n");
}

/// A readonly property is refused at binding time with PHP's runtime Error, not a compile error.
#[test]
fn test_property_receiver_readonly_throws_indirect_modification_error() {
    assert_heap_clean_output(r#"<?php
class Bag {
    public readonly array $items;
    public function __construct() { $this->items = [1, 2]; }
}
function value() { echo "V;"; return 3; }
$bag = new Bag;
try { array_unshift($bag->items, value()); }
catch (Error $error) { echo get_class($error), ":", $error->getMessage(), "\n"; }
echo implode(",", $bag->items), "\n";
"#, "Error:Cannot indirectly modify readonly property Bag::$items\n1,2\n");
}

/// A receiver whose class is only known at run time still compiles and mutates its property.
#[test]
fn test_property_receiver_unknown_object_class_still_runs() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = [1, 2]; }
function make(): mixed { return new Bag; }
array_unshift(make()->items, 3);
echo "end\n";
"#, "end\n");
}

/// All supported targets lower a live property reference before the nested mutation.
#[test]
fn test_property_receiver_live_reference_all_target_lowering() {
    let dir = make_cli_test_dir("elephc_property_receiver_targets");
    let path = dir.join("main.php");
    for call in [
        "array_unshift($bag->items, (int)array_shift($bag->items));",
        "$prepend = array_unshift(...); $prepend($bag->items, (int)array_shift($bag->items));",
        "$prepend = \"array_unshift\"; $prepend($bag->items, (int)array_shift($bag->items));",
    ] {
        let source = r#"<?php
class Bag { public $items = [1, 2]; }
function rotate(Bag $bag): void {
    __CALL__
}
rotate(new Bag);
"#.replace("__CALL__", call);
        std::fs::write(&path, source).expect("write property receiver target fixture");
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut command = elephc_cli_command(&dir);
            command.args(["--emit-ir", "--target", target]);
            if target.starts_with("ios-") {
                command.args(["--emit", "staticlib"]);
            }
            let output = command.arg(&path).output().expect("emit property receiver EIR");
            assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
            let ir = String::from_utf8(output.stdout).expect("UTF-8 target EIR");
            let body = ir.split("function rotate(").nth(1).expect("rotate function")
                .split("\n  function ").next().expect("rotate body");
            let capture = body.find(" = load_prop_ref_cell ").expect("capture property reference");
            let shift = body.find("runtime.array_shift").expect("nested shift");
            let unshift = body.find("runtime.array_unshift").expect("outer unshift");
            assert!(capture < shift && shift < unshift, "{target}: {body}");
            assert!(body[unshift..].contains("pop_call_operand_owner "), "{target}: {body}");
        }
    }
    std::fs::remove_dir_all(dir).expect("remove property receiver target fixture");
}

/// First-class builtin syntax captures the same property cell as a direct invocation.
#[test]
fn test_property_receiver_first_class_callable_observes_argument_mutation() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = [1, 2]; }
$bag = new Bag;
$prepend = array_unshift(...);
$prepend($bag->items, (int)array_shift($bag->items));
echo count($bag->items), "|", implode(",", $bag->items), "\n";
"#, "2|1,2\n");
}

/// A string callable resolved during lowering still captures before evaluating its value.
#[test]
fn test_property_receiver_string_callable_observes_argument_mutation() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = [1, 2]; }
$bag = new Bag;
$prepend = "array_unshift";
$prepend($bag->items, (int)array_shift($bag->items));
echo count($bag->items), "|", implode(",", $bag->items), "\n";
"#, "2|1,2\n");
}

/// Potential reference storage does not make by-value callable arguments observe later writes.
#[test]
fn test_property_receiver_value_callable_keeps_its_snapshot() {
    assert_heap_clean_output(r#"<?php
class Bag { public $items = [1, 2]; }
function observe($items, $ignored) { echo implode(",", $items), "|"; }
$bag = new Bag;
$invoke = "observe";
$invoke($bag->items, (int)array_shift($bag->items));
echo implode(",", $bag->items), "\n";
"#, "1,2|2\n");
}

/// An unresolved by-value callable can read readonly array properties without taking a reference.
#[test]
fn test_property_receiver_value_callable_accepts_readonly_storage() {
    assert_heap_clean_output(r#"<?php
class Bag {
    public readonly array $items;
    public function __construct() { $this->items = [1, 2]; }
}
function size(array $items) { return count($items); }
$bag = new Bag;
$invoke = "size";
echo $invoke($bag->items), "\n";
"#, "2\n");
}

/// A throwing temporary-object destructor leaves the property cell reachable by unwind cleanup.
#[test]
fn test_property_receiver_throwing_owner_retires_reference_lease() {
    assert_heap_clean_output(r#"<?php
class Payload { public function __destruct() { echo "P;"; } }
class Bag {
 public $items = [];
 public function __construct() { $this->items = [1, new Payload]; }
 public function __destruct() { echo "D;"; throw new Exception("owner"); }
}
function make() { return new Bag; }
function value() { echo "V;"; return 3; }
try { array_unshift(make()->items, value()); }
catch (Exception $error) { echo "C;"; unset($error); }
echo "end\n";
"#, "D;P;C;end\n");
}

/// Concrete owning temporaries retain their payloads after the call's argument roots are retired.
#[test]
fn test_property_receiver_fresh_mixed_values_keep_owned_payloads() {
    assert_heap_clean_output(r#"<?php
class Payload {
 public $number = 7;
 public function __destruct() { echo "D;"; }
}
class Bag { public $items = [0, null]; }
$bag = new Bag;
array_unshift($bag->items, new Payload, str_repeat("x", $argc + 2));
echo $bag->items[0]->number, ":", strlen($bag->items[1]), ";";
unset($bag); echo "end\n";
"#, "7:3;D;end\n");
}

/// Retiring the hidden lease leaves receiver self-cycles available to the normal collector.
#[test]
fn test_property_receiver_self_cycle_is_collectable_after_the_call() {
    assert_heap_clean_output(r#"<?php
class Bag {
 public $items = [0, null];
 public function __destruct() { echo "D;"; }
}
$bag = new Bag;
array_unshift($bag->items, $bag);
unset($bag);
gc_collect_cycles();
echo "end\n";
"#, "D;end\n");
}
