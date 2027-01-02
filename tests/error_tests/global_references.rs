//! Purpose:
//! Checks the diagnostics for by-reference uses a program global cannot support.
//!
//! Called from:
//! - The diagnostic integration test root.
//!
//! Key details:
//! - A shared global stores a boxed value, which a typed scalar parameter cannot address.

use super::*;

/// Typed scalar parameters refuse a shared global at top level and inside a function.
#[test]
fn test_error_typed_reference_parameter_refuses_a_global() {
    for ty in ["int", "float", "bool", "string", "?int"] {
        for source in [
            format!("<?php function f({ty} &$a) {{}} function s() {{ global $x; echo $x; }} $x = null; f($x);"),
            format!("<?php function f({ty} &$a) {{}} function g() {{ global $x; f($x); }} $x = null; g();"),
        ] {
            expect_error(&source, "global $x is stored as `mixed` and cannot back a by-reference parameter");
        }
    }
    for source in [
        "<?php class K { function m(int &$a) {} } function g() { global $x; $k = new K; $k->m($x); } $x = 1; g();",
        "<?php class K { static function m(int &$a) {} } function g() { global $x; K::m($x); } $x = 1; g();",
        "<?php class K { function __construct(int &$a) {} } function g() { global $x; new K($x); } $x = 1; g();",
        "<?php function g() { global $x; $f = function (int &$a) {}; $f($x); } $x = 1; g();",
    ] {
        expect_error(source, "global $x is stored as `mixed` and cannot back a by-reference parameter");
    }
}

/// The parameters whose storage a global can share, and a name no function shares, are accepted.
#[test]
fn test_global_reference_accepts_boxed_parameters() {
    for (ty, value) in [
        ("", "1"), ("mixed", "1"), ("?array", "null"), ("?string", "null"), ("array", "[1]"),
    ] {
        expect_no_error(&format!(
            "<?php function f({ty} &$a) {{}} function g() {{ global $x; f($x); }} $x = {value}; g();"
        ));
    }
    expect_no_error("<?php function f(int &$a) { $a++; } $x = 1; f($x); echo $x;");
}

/// A name that may still be the global when the call runs keeps the refusal.
#[test]
fn test_error_typed_reference_parameter_refuses_a_possibly_detached_global() {
    for body in [
        "if ($n) { unset($x); } f($x);",
        "unset($x); $x = 1; global $x; f($x);",
        "while ($n--) { f($x); unset($x); }",
        "if ($n) { $y = 1; $x = &$y; } f($x);",
    ] {
        expect_error(
            &format!("<?php function f(int &$a) {{}} function g($n) {{ global $x; {body} }} $x = 1; g(1);"),
            "global $x is stored as `mixed` and cannot back a by-reference parameter",
        );
    }
}
