//! Purpose:
//! Checks the diagnostics for writes that would change an array's element storage behind a
//! reference or a declaration that cannot follow the change.
//!
//! Called from:
//! - The `error_tests` integration-test root through Rust's test harness.
//!
//! Key details:
//! - A `=&` cell this frame creates is boxed instead (`codegen::arrays::reference_alias_storage`).
//!   Captured, static and property storage has other readers, so these programs are refused.

use super::*;

/// A shared cell that belongs to a static local cannot be boxed for one alias.
#[test]
fn test_error_reference_alias_of_static_local_rejects_element_storage_change() {
    expect_error(
        r#"<?php function f() { static $x = [1]; $a = &$x; $a[] = "z"; return $x; } f();"#,
        "cannot change the array storage of $a while $x may refer to the same array",
    );
}

/// An alias of an untyped property cannot change the element type other code reads.
#[test]
fn test_error_property_alias_rejects_element_storage_change() {
    for write in [r#"$a[] = "x";"#, r#"$a = ["x", 2.5];"#] {
        expect_error(
            &format!("<?php class C {{ public $p = [1, 2]; }} $o = new C(); $a = &$o->p; {write} echo $o->p[0];"),
            "cannot change the array storage of $a while it refers to a property",
        );
        expect_error(
            &format!("<?php class C {{ public static $p = [1, 2]; }} $a = &C::$p; {write} echo C::$p[0];"),
            "cannot change the array storage of $a while it refers to a property",
        );
    }
}

/// A declared `array<int>` local refuses values and arrays of another element type.
#[test]
fn test_error_declared_array_local_rejects_widening_builtin_and_rebinding() {
    for write in [
        r#"array_push($a, "x");"#,
        r#"array_push($a, ...["x"]);"#,
        r#"array_splice($a, 0, 1, ["x"]);"#,
    ] {
        expect_error(
            &format!("<?php array<int> $a = [1]; {write}"),
            "cannot store string into $a declared as array<int>",
        );
    }
    expect_error(
        r#"<?php array<int> $a = [1]; $a = ["x", 2.5];"#,
        "cannot store array<mixed> into $a declared as array<int>",
    );
}
