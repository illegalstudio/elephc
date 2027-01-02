//! Purpose:
//! End-to-end codegen tests for ReflectionClass and ReflectionObject
//! construction helpers over reflected class metadata.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Covers inherited ReflectionObject construction helpers that must route
//!   through the same dynamic class-name lowering as ReflectionClass.

use super::*;

/// Dynamic and constructorless stdClass allocation reserve the hash tail used by property writes.
#[test]
fn test_dynamic_stdclass_factories_preserve_property_storage_and_heap_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function dynamicStdClassFactory(string $class): mixed { return new $class(); }
function constructorlessStdClassFactory(string $class): mixed {
    return __elephc_new_without_constructor($class);
}
for ($index = 0; $index < 4; $index++) {
    $first = dynamicStdClassFactory('stdClass');
    $second = constructorlessStdClassFactory('stdClass');
    $first->value = 'first'; $second->value = 'second';
    echo $first->value, ':', $second->value, '|';
    unset($first, $second);
}
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "first:second|".repeat(4));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `ReflectionObject` inherits working construction helpers from `ReflectionClass`.
#[test]
fn test_reflection_object_construction_helpers_use_runtime_class() {
    let out = compile_and_run_capture(
        r#"<?php
class ReflectObjectConstructBase {}
class ReflectObjectConstructChild extends ReflectObjectConstructBase {
    public function __construct(string $left = "L", string $right = "R") {
        echo $left . $right . "|";
    }
}

$object = new ReflectObjectConstructChild("I", "N");
$ref = new ReflectionObject($object);
$first = $ref->newInstance("A", "B");
echo get_class($first) . ":";
$second = $ref->newInstanceArgs(["right" => "Y", "left" => "X"]);
echo get_class($second) . ":";
$third = $ref->newInstance(right: "N", left: "M");
echo get_class($third) . ":";
$fourth = $ref->newInstanceWithoutConstructor();
echo get_class($fourth);
"#,
    );
    assert!(
        out.success,
        "program failed: stdout={:?} stderr={}",
        out.stdout, out.stderr
    );
    assert_eq!(
        out.stdout,
        "IN|AB|ReflectObjectConstructChild:XY|ReflectObjectConstructChild:MN|ReflectObjectConstructChild:ReflectObjectConstructChild"
    );
}

/// Verifies `ReflectionClass` construction helpers support inferred constructor signatures.
#[test]
fn test_reflection_class_construction_helpers_call_inferred_constructor_signature() {
    let out = compile_and_run_capture(
        r#"<?php
class ReflectConstructInferredTarget {
    public function __construct($left, $right = "B") {
        echo $left . $right . "|";
    }
}

$ref = new ReflectionClass(ReflectConstructInferredTarget::class);
$ref->newInstance("A", "C");
$ref->newInstanceArgs(["right" => "Y", "left" => "X"]);
$ref->newInstance(right: "N", left: "M");
"#,
    );
    assert!(
        out.success,
        "program failed: stdout={:?} stderr={}",
        out.stdout, out.stderr
    );
    assert_eq!(out.stdout, "AC|XY|MN|");
}

/// A `newInstance*()` form the compiler cannot forward yet ends its block with a runtime fatal;
/// the expression around it (a typed return, an arrow function's body) must still lower, so the
/// program compiles and runs whenever that call is not reached.
#[test]
fn test_reflection_class_unsupported_forwarding_lowers_inside_returns() {
    let out = compile_and_run(r#"<?php
function spread(ReflectionClass $reflection, array $args): object {
    return $reflection->newInstance(...$args);
}
function from_array(ReflectionClass $reflection, array $args) {
    return $reflection->newInstanceArgs($args);
}
$make = fn(ReflectionClass $reflection, array $args) => $reflection->newInstance(...$args);
if ($argc > 5) {
    var_dump(spread(new ReflectionClass("stdClass"), []), from_array(new ReflectionClass("stdClass"), []), $make(new ReflectionClass("stdClass"), []));
}
echo "compiled\n";
"#);
    assert_eq!(out, "compiled\n");
}

/// A class whose `get_constructor` handler refuses it throws that `Error`; one positional argument,
/// or any element given to `newInstanceArgs()`, makes it the previous of a `ReflectionException`.
#[test]
fn test_reflection_new_instance_chains_the_refusal_of_unconstructible_classes() {
    let out = compile_and_run(r#"<?php
foreach (['Closure', 'Generator', 'Directory'] as $name) {
    $class = new ReflectionClass($name);
    $calls = [
        fn() => $class->newInstance(),
        fn() => $class->newInstance(named: 1),
        fn() => $class->newInstance(1, named: 1),
        fn() => $class->newInstanceArgs(['named' => 1]),
    ];
    foreach ($calls as $call) {
        try {
            $call();
        } catch (Throwable $e) {
            echo get_class($e), ": ", $e->getMessage(), " <- ", $e->getPrevious()?->getMessage() ?? "none", "\n";
        }
    }
}
echo get_class((new ReflectionClass('Directory'))->newInstanceWithoutConstructor()), "\n";
"#);
    assert_eq!(out, r#"Error: Instantiation of class Closure is not allowed <- none
Error: Instantiation of class Closure is not allowed <- none
ReflectionException: Class Closure does not have a constructor, so you cannot pass any constructor arguments <- Instantiation of class Closure is not allowed
ReflectionException: Class Closure does not have a constructor, so you cannot pass any constructor arguments <- Instantiation of class Closure is not allowed
Error: The "Generator" class is reserved for internal use and cannot be manually instantiated <- none
Error: The "Generator" class is reserved for internal use and cannot be manually instantiated <- none
ReflectionException: Class Generator does not have a constructor, so you cannot pass any constructor arguments <- The "Generator" class is reserved for internal use and cannot be manually instantiated
ReflectionException: Class Generator does not have a constructor, so you cannot pass any constructor arguments <- The "Generator" class is reserved for internal use and cannot be manually instantiated
Error: Cannot directly construct Directory, use dir() instead <- none
Error: Cannot directly construct Directory, use dir() instead <- none
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments <- Cannot directly construct Directory, use dir() instead
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments <- Cannot directly construct Directory, use dir() instead
Directory
"#);
}
