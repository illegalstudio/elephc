//! Purpose:
//! End-to-end coverage of a property that only ever holds null used as an array element.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A null-only property is typed `Void`; an indexed literal stamped its element `Void` and
//!   EIR codegen refused `array_push for PHP type Void`. The element is now boxed `mixed`, like
//!   a literal `null`.
//! - Expected output is real `php` 8.5 output for the exact fixture text.

use super::*;

/// The reproduction: static properties that only hold null inside an array literal.
#[test]
fn test_array_literal_accepts_null_only_static_properties() {
    let out = compile_and_run(
        r#"<?php
class S { public static $a; public static $b = null; }
var_dump([S::$a, S::$b, $argc]);
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  NULL\n  [1]=>\n  NULL\n  [2]=>\n  int(1)\n}\n"
    );
}

/// Instance null-only properties in an indexed literal and as associative values.
#[test]
fn test_array_literal_accepts_null_only_instance_properties() {
    let out = compile_and_run(
        r#"<?php
class S { public static $a; }
class I { public $p; public $q = null; }
$o = new I;
var_dump([$o->p, $o->q, $argc]);
var_dump(['k' => S::$a, 'j' => $o->p, 'n' => $argc]);
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  NULL\n  [1]=>\n  NULL\n  [2]=>\n  int(1)\n}\n\
         array(3) {\n  [\"k\"]=>\n  NULL\n  [\"j\"]=>\n  NULL\n  [\"n\"]=>\n  int(1)\n}\n"
    );
}

/// Pushing, appending, nesting, returning, interpolating and exporting a null-only property.
#[test]
fn test_null_only_property_through_push_nesting_return_and_export() {
    let out = compile_and_run(
        r#"<?php
class S { public static $a; public static $b = null; }
class I { public $p; public $q = null; }
function ret() { return [S::$a, $GLOBALS['argc']]; }
$o = new I;
$arr = [1];
array_push($arr, S::$a);
$arr[] = S::$b;
$arr[] = $o->p;
var_dump($arr);
var_dump([[S::$a, $argc], [$o->q]]);
var_dump(ret());
echo "x{$o->p}y" . S::$a . "z\n";
var_export([S::$a, $o->q, $argc]);
echo "\n";
"#,
    );
    assert_eq!(
        out,
        "array(4) {\n  [0]=>\n  int(1)\n  [1]=>\n  NULL\n  [2]=>\n  NULL\n  [3]=>\n  NULL\n}\n\
         array(2) {\n  [0]=>\n  array(2) {\n    [0]=>\n    NULL\n    [1]=>\n    int(1)\n  }\n  [1]=>\n  array(1) {\n    [0]=>\n    NULL\n  }\n}\n\
         array(2) {\n  [0]=>\n  NULL\n  [1]=>\n  int(1)\n}\n\
         xyz\n\
         array (\n  0 => NULL,\n  1 => NULL,\n  2 => 1,\n)\n"
    );
}
