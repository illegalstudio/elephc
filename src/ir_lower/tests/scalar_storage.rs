//! Purpose:
//! Pins the storage of scalar values that a wrong static type would truncate: float step elements,
//! by-reference capture cells, and reads of a float array that may miss.
//!
//! Called from:
//! - The AST-to-EIR unit test suite.
//!
//! Key details:
//! - Every supported target is lowered, because boxing decides each target's value and return ABI.
//! - A numeric read must stay raw: boxing it would allocate on every access of a float loop.

use crate::codegen::platform::Target;
use crate::ir::{Function, Module, Op};
use crate::types::PhpType;
use std::path::Path;

/// Lowers `source` for every supported target and passes each module to `check`.
fn for_each_target(source: &str, check: impl Fn(&str, &Module)) {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        check(name, &module);
    }
}

/// Finds the lowered function called `name`.
fn function<'m>(module: &'m Module, name: &str) -> &'m Function {
    module.functions.iter().find(|function| function.name == name).expect("lowered function")
}

/// Returns the PHP result type of every array element read in `function`.
fn element_reads(function: &Function) -> Vec<PhpType> {
    function.instructions.iter()
        .filter(|inst| inst.op == Op::ArrayGet)
        .map(|inst| inst.result_php_type.clone())
        .collect()
}

/// A read whose consumer sees null is boxed, and one used as a number stays a raw float.
#[test]
fn only_null_observing_float_reads_are_boxed() {
    let source = r#"<?php
function returned() { $a = [1.5, 2.5]; return @$a[7]; }
function argument() { $a = [1.5, 2.5]; var_dump(@$a[7]); }
function stored() { $a = [1.5, 2.5]; $x = @$a[7]; var_dump($x); }
function number(int $i) { $a = [1.5, 2.5]; $x = $a[$i]; return $x * 2.0 + $a[$i]; }
function declared(int $i): float { $a = [1.5, 2.5]; return $a[$i]; }
var_dump(returned()); argument(); stored(); echo number($argc), declared($argc);
"#;
    for_each_target(source, |target, module| {
        for name in ["returned", "argument", "stored"] {
            assert_eq!(element_reads(function(module, name)), [PhpType::Mixed], "{target}: {name}");
        }
        assert_eq!(function(module, "returned").return_php_type, PhpType::Mixed, "{target}");
        for (name, reads) in [("number", 2), ("declared", 1)] {
            assert_eq!(
                element_reads(function(module, name)), vec![PhpType::Float; reads], "{target}: {name}",
            );
            assert_eq!(function(module, name).return_php_type, PhpType::Float, "{target}: {name}");
        }
    });
}

/// The closure parameter that carries the cell is boxed for a null capture and for an int one
/// that later takes a float, and stays an int when only ints are stored.
#[test]
fn by_reference_capture_cells_hold_every_later_store() {
    let source = r#"<?php
function from_null() { $n = null; $g = function () use (&$n) { return $n; }; $n = 2.5; var_dump($g()); }
function from_int() { $m = 1; $g = function () use (&$m) { return $m; }; $m = 2.5; var_dump($g()); }
function ints() { $k = 1; $g = function () use (&$k) { return $k; }; $k = 2; var_dump($g()); }
from_null(); from_int(); ints();
"#;
    for_each_target(source, |target, module| {
        let mut seen = 0;
        for closure in &module.closures {
            for param in &closure.params {
                let expected = match param.name.as_str() {
                    "n" | "m" => PhpType::Mixed,
                    "k" => PhpType::Int,
                    _ => continue,
                };
                assert_eq!(param.php_type, expected, "{target}: ${}", param.name);
                seen += 1;
            }
        }
        assert_eq!(seen, 3, "{target}: captures inspected");
    });
}

/// `[$x++]` over a float is an `array<float>`, and over an int stays an `array<int>`.
#[test]
fn step_literal_elements_follow_the_operand() {
    let source = r#"<?php
function floats() { $x = 1.5; $a = [$x++]; return $a; }
function ints() { $i = 1; $a = [$i++]; return $a; }
echo floats()[0], ints()[0];
"#;
    for_each_target(source, |target, module| {
        for (name, element) in [("floats", PhpType::Float), ("ints", PhpType::Int)] {
            let literal = function(module, name).instructions.iter()
                .find(|inst| inst.op == Op::ArrayNew)
                .map(|inst| inst.result_php_type.clone());
            assert_eq!(literal, Some(PhpType::Array(Box::new(element))), "{target}: {name}");
        }
    });
}
