//! Purpose:
//! Pins the lifetime of object temporaries inspected through class-name metadata.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Returned names do not own or borrow the inspected object or an array read cell.
//! - Destructors expose both delayed cleanup and invalid early release of borrowed inputs.

use crate::support::*;

/// Echo releases detached string reads from widened locals without consuming concrete borrows.
#[test]
fn test_core_echo_widened_class_names_preserves_borrowed_strings() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class EchoNameParent {}
class EchoNameChild extends EchoNameParent {}
function echoBorrowedName(string $name): void { echo $name, ":", $name, "|"; }
$source = 'return new EchoNameChild(); // ' . $argc;
for ($i = 0; $i < 3; $i++) {
    $object = eval($source);
    $name = get_class($object);
    $parent = get_parent_class($object);
    unset($object);
    echo $name, ":", $parent, "|";
    echoBorrowedName($name);
    echo $name, ":", $parent, "|";
    unset($name, $parent);
}
unset($source);
echo "done";
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout,
        "EchoNameChild:EchoNameParent|EchoNameChild:EchoNameChild|EchoNameChild:EchoNameParent|".repeat(3) + "done",
        "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// AOT class-name reads retire eval bridge cells and preserve names after their objects die.
#[test]
fn test_core_eval_class_name_bridge_results_have_independent_owners() {
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(r#"<?php
class EvalNameBase {}
class EvalNameChild extends EvalNameBase {}
$source = 'return new EvalNameChild();' . ' // ' . $argc;
for ($iteration = 0; $iteration < 3; $iteration++) {
    $object = eval($source);
    echo GET_CLASS($object), ":", \get_parent_class($object), "|";
    $name = get_class($object);
    $parent = get_parent_class($object);
    unset($object);
    echo $name, ":", $parent, "|";
    unset($name, $parent);
}
echo "done";
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, format!("{}done", "EvalNameChild:EvalNameBase|".repeat(6)),
        "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}\nuser assembly:\n{}", out.stderr, assembly);
}

/// Boxed reads retire after metadata lookup while the retained source still owns its object.
#[test]
fn test_core_class_name_reads_do_not_retain_inspected_objects() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class InspectedNameBase {}
class InspectedNameChild extends InspectedNameBase {
    public function __destruct() { echo "drop|"; }
}
function inspectedNameRows(): array { return [new InspectedNameChild()]; }
$rows = inspectedNameRows();
$name = GET_CLASS($rows[0]);
$parent = \get_parent_class($rows[0]);
echo $name, ":", $parent, "|";
unset($rows);
echo $name, ":", $parent, "|done";
unset($name, $parent);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout,
        "InspectedNameChild:InspectedNameBase|drop|InspectedNameChild:InspectedNameBase|done",
        "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `::class` on a Mixed foreach element subscription releases its receiver temporary once.
///
/// The `get_class` call already retires the owned Mixed box; releasing it again freed the
/// listener cell still owned by the source array, so a later `instanceof` read it as lost.
#[test]
fn test_core_object_class_name_on_foreach_mixed_element_releases_once() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ForeachClassNameOwner { public function m(): void {} }
$owner = new ForeachClassNameOwner();
$listeners = [[$owner, 'm'], [$owner, 'm']];
foreach ($listeners as $listener) {
    echo $listener[0]::class, "|";
}
echo ($listeners[0][0] instanceof ForeachClassNameOwner) ? "alive" : "lost", "|";
echo ($listeners[1][0] instanceof ForeachClassNameOwner) ? "alive" : "lost", "|";
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ForeachClassNameOwner|ForeachClassNameOwner|alive|alive|",
        "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `::class` on nested callable descriptor arrays in a keyed registry releases its receiver
/// temporary once and keeps the shared owner alive for both list and nested-map shapes.
#[test]
fn test_core_object_class_name_on_nested_callable_descriptor_registry_releases_once() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NestedRegistryCallableOwner { public function handle(): void {} }
$owner = new NestedRegistryCallableOwner();
$registry = [
    'listeners' => [[$owner, 'handle']],
    'handlers' => ['nested' => [$owner, 'handle']],
];
foreach ($registry as $group) {
    if (isset($group['nested'])) {
        echo $group['nested'][0]::class, '|';
        continue;
    }
    foreach ($group as $descriptor) {
        echo $descriptor[0]::class, '|';
    }
}
echo ($registry['listeners'][0][0] instanceof NestedRegistryCallableOwner) ? 'alive' : 'lost', '|';
echo ($registry['handlers']['nested'][0] instanceof NestedRegistryCallableOwner) ? 'alive' : 'lost', '|';
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "NestedRegistryCallableOwner|NestedRegistryCallableOwner|alive|alive|",
        "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Temporary object destruction happens before the class-name result is consumed, even on throw.
#[test]
fn test_core_class_name_temporary_destructor_throw_remains_catchable() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowingNameOwner {
    public function __destruct() { echo "drop|"; throw new Exception("stop"); }
}
function throwingNameRows(): array { return [new ThrowingNameOwner()]; }
try { echo get_class(throwingNameRows()[0]), "unexpected"; }
catch (Exception $error) { echo $error->getMessage(), "|"; unset($error); }
echo "done";
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "drop|stop|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Boxed closure reads and incomplete objects retain their independent metadata-name results.
#[test]
fn test_core_special_class_names_outlive_their_inspected_cells() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ClosureNameOwner { public function __destruct() { echo "drop|"; } }
function closureNameRows(): array {
    $owner = new ClosureNameOwner();
    return [function() use ($owner): void {}];
}
$rows = closureNameRows();
$name = get_class($rows[0]);
unset($rows);
echo $name, "|";
$unknown = get_class(unserialize('O:7:"Missing":0:{}'));
echo $unknown;
unset($name, $unknown);
"#);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "drop|Closure|__PHP_Incomplete_Class", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
