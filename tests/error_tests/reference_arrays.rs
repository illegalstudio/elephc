//! Purpose:
//! Checks diagnostics for unsupported by-reference array-literal element shapes.
//!
//! Called from:
//! - The `error_tests` integration-test root through Rust's test harness.
//!
//! Key details:
//! - Lowering materializes a reference element by rebinding a local to the new entry's cell, so
//!   only variables are accepted today; other lvalues fail before code generation.
//! - A bare reference after a spread has no compile-time integer key to promote.

use super::*;

/// Rejects a temporary expression as a reference element.
#[test]
fn reference_array_element_requires_a_variable() {
    expect_error(
        "<?php $refs = [&1];",
        "Reference array elements must reference a variable",
    );
    expect_error(
        "<?php $refs = [&$items[0]];",
        "Reference array elements must reference a variable",
    );
}

/// Rejects a bare reference after a spread until its runtime key can be promoted.
#[test]
fn bare_reference_after_spread_is_rejected() {
    expect_error(
        "<?php $refs = [...$items, &$value];",
        "Reference array elements after a spread are not supported",
    );
}

/// Rejects reference assignment to an undeclared dynamic property slot.
#[test]
fn dynamic_property_reference_is_rejected() {
    expect_error(
        "<?php $o = new stdClass(); $o->p = &$value;",
        "Reference assignment to a dynamic property is not supported; declare the property on the class",
    );
}

/// Rejects a reference element that targets PHP's global symbol table.
#[test]
fn globals_reference_element_is_rejected() {
    expect_error(
        "<?php $refs = [&$GLOBALS];",
        "$GLOBALS can only be modified using the $GLOBALS[$name] = $value syntax",
    );
}

/// Rejects reference appends until the writer can allocate the new element key and cell.
#[test]
fn reference_append_is_rejected() {
    expect_error(
        "<?php $array = []; $value = 1; $array[] = &$value;",
        "Reference append (`$array[] = &$value`) is not supported",
    );
    expect_error(
        "<?php $array = [[1]]; $value = 1; $array[0][] = &$value;",
        "Reference append (`$array[] = &$value`) is not supported",
    );
}

/// The reverse property direction requires a variable source it can share.
#[test]
fn property_reference_assignment_requires_a_variable_source() {
    expect_error(
        "<?php class Box { public mixed $value; } $box = new Box(); $box->value = &1;",
        "Reference assignment source must be a variable",
    );
}

/// A static property can join a local's reference set, but only through a variable or
/// property-access source.
#[test]
fn static_property_reference_assignment_requires_a_variable_source() {
    expect_error(
        "<?php class Box { public static mixed $value; } Box::$value = &1;",
        "Reference assignment source must be a local variable or property access",
    );
}

/// A nested chain rooted in a property still has no storage-replacement primitive.
#[test]
fn nested_property_rooted_reference_assignment_is_rejected() {
    expect_error(
        "<?php class Box { public array $items = [[1]]; } $box = new Box(); $value = 1; $box->items[0][0] = &$value;",
        "Reference assignment to a property array element is not supported",
    );
}

/// A nested chain still requires a variable source the writer can rebind.
#[test]
fn nested_array_element_reference_assignment_requires_a_variable_source() {
    expect_error(
        "<?php $array = [[1]]; $array[0][0] = &1;",
        "Reference assignment source must be a variable",
    );
}

/// A nested chain rooted in the global table keeps the program-global diagnostic.
#[test]
fn nested_globals_rooted_reference_assignment_is_rejected() {
    expect_error(
        "<?php $value = 1; $GLOBALS['a']['b'] = &$value;",
        "Reference assignment to a $GLOBALS element is not supported",
    );
}

/// A property array element cannot expose its entry's storage to the reference writer.
#[test]
fn property_array_element_reference_assignment_is_rejected() {
    expect_error(
        "<?php class Box { public array $items = [1]; } $box = new Box(); $value = 1; $box->items[0] = &$value;",
        "Reference assignment to a property array element is not supported",
    );
}

/// A temporary array base has no variable storage for the reference writer to replace.
#[test]
fn temporary_array_reference_assignment_is_rejected() {
    expect_error(
        "<?php function items(): array { return [1]; } $value = 1; items()[0] = &$value;",
        "Reference assignment to an array element requires a variable array",
    );
}

/// A string offset is not reference storage in PHP.
#[test]
fn string_offset_reference_assignment_is_rejected() {
    expect_error(
        "<?php $text = \"abc\"; $value = \"Z\"; $text[0] = &$value;",
        "Cannot create references to/from string offsets",
    );
}

/// The global table has no storage-replacement primitive for a target-direction reference.
#[test]
fn global_target_reference_assignment_is_rejected() {
    expect_error(
        "<?php $local = 1; $GLOBALS[\"value\"] =& $local;",
        "Reference assignment to a $GLOBALS element is not supported; use `$value =& $GLOBALS['name']` to alias the global",
    );
}

/// A second target-direction static-property reference bind must not clobber the first alias.
#[test]
fn static_property_reference_rebinding_is_rejected() {
    expect_error(
        "<?php class C { public static mixed $p = 1; } $a = 1; $b = 2; C::$p =& $a; C::$p =& $b;",
        "Reference assignment to a static property that already has an alias is not supported; use `$alias =& Class::$property` instead",
    );
}
