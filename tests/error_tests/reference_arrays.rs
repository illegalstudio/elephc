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
        "Reference elements in array literals currently require a variable",
    );
    // php accepts an element of an undefined array here: it creates the element as a reference.
    expect_php_accepts(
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

/// php accepts reference assignment to a property slot, including an undeclared one.
#[test]
fn dynamic_property_reference_matches_php() {
    expect_php_accepts(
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

/// php accepts a reference append: the new element is created as a reference.
#[test]
fn reference_append_matches_php() {
    expect_php_accepts(
        "<?php $array = []; $value = 1; $array[] = &$value;",
        "Reference append (`$array[] = &$value`) is not supported",
    );
    expect_php_accepts(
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

/// php accepts a reference assignment to a property slot from a local variable.
#[test]
fn property_reference_assignment_matches_php() {
    expect_php_accepts(
        "<?php class Box { public mixed $value; } $box = new Box(); $value = 1; $box->value = &$value;",
        "Reference assignment to a property is not supported",
    );
}

/// A static property can join a local's reference set, but only through a variable source.
#[test]
fn static_property_reference_assignment_requires_a_variable_source() {
    expect_error(
        "<?php class Box { public static mixed $value; } Box::$value = &1;",
        "Static property reference assignment requires a local variable source",
    );
}

/// A nested element needs a temporary intermediate cell the two-step lowering cannot bind.
#[test]
fn nested_array_element_reference_assignment_matches_php() {
    expect_php_accepts(
        "<?php $array = [[1]]; $value = 1; $array[0][0] = &$value;",
        "Reference assignment to a nested array element is not supported",
    );
}

/// A property array element cannot expose its entry's storage to the reference writer.
#[test]
fn property_array_element_reference_assignment_matches_php() {
    expect_php_accepts(
        "<?php class Box { public array $items = [1]; } $box = new Box(); $value = 1; $box->items[0] = &$value;",
        "Reference assignment to a property array element is not supported",
    );
}

/// A temporary array base has no variable storage to bind: php compiles the statement and throws
/// `Error: Cannot assign by reference to an array dimension of an object` when it runs.
#[test]
fn temporary_array_reference_assignment_matches_php() {
    expect_php_accepts(
        "<?php function items(): array { return [1]; } $value = 1; items()[0] = &$value;",
        "Reference assignment to an array element requires a variable array",
    );
}

/// `$GLOBALS['k'] = &$value` rebinds the global's reference cell, as php does: the program
/// compiles (its output is pinned by `test_globals_element_reference_assignment_matches_php`).
#[test]
fn globals_reference_assignment_matches_php() {
    expect_php_accepts(
        "<?php $value = 1; $GLOBALS[\"k\"] = &$value;",
        "Reference assignment to a $GLOBALS element is not supported",
    );
}

/// A string offset is not reference storage in PHP: the assignment compiles and throws
/// `Error: Cannot create references to/from string offsets` when it runs.
#[test]
fn string_offset_reference_assignment_is_rejected() {
    expect_php_accepts(
        "<?php $text = \"abc\"; $value = \"Z\"; $text[0] = &$value;",
        "Cannot create references to/from string offsets",
    );
}

/// A target-direction `$GLOBALS["name"] =& $local` binds the global to the local's cell, as php
/// does; the program compiles (its output is pinned by
/// `test_global_target_reference_assignment_aliases_the_local`).
#[test]
fn global_target_reference_assignment_is_rejected() {
    expect_php_accepts(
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

/// A property reference assignment through a scoped-call receiver compiles, as in php.
#[test]
fn scoped_receiver_property_reference_assignment_matches_php() {
    expect_php_accepts(
        "<?php class Factory { public static function make(): object { return new stdClass; } } $value = 1; Factory::make()->slot = &$value;",
        "Reference assignment to a property is not supported",
    );
}
