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

/// Returns the element type of the first array literal in `function`.
fn literal_element(function: &Function) -> Option<PhpType> {
    function.instructions.iter().find(|inst| inst.op == Op::ArrayNew).and_then(|inst| {
        match &inst.result_php_type {
            PhpType::Array(element) => Some((**element).clone()),
            _ => None,
        }
    })
}

/// `[++$k]` over an int can overflow to a float, so its slots are boxed.
#[test]
fn pre_step_int_literal_elements_hold_an_overflow() {
    let source = r#"<?php
function up(int $k) { $a = [++$k]; return $a; }
function down(int $k) { $a = [--$k, 1]; return $a; }
echo count(up($argc)), count(down($argc));
"#;
    for_each_target(source, |target, module| {
        for name in ["up", "down"] {
            assert_eq!(literal_element(function(module, name)), Some(PhpType::Mixed), "{target}: {name}");
        }
    });
}

/// `@` on a read boxes it where the value is stored, added to an int or returned undeclared.
#[test]
fn suppressed_reads_are_boxed_where_a_miss_is_kept() {
    let source = r#"<?php
function appended(int $i) { $a = [1.5]; $q = []; $q[] = @$a[$i]; return count($q); }
function keyed(int $i) { $a = [1.5]; $q = [2.5]; $q[0] = @$a[$i]; return count($q); }
function added(int $i) { $a = [1.5]; return @$a[$i] + 1; }
function text(int $i) { $a = ["x"]; return @$a[$i]; }
function whole(int $i) { $a = [1, 2]; return @$a[$i]; }
echo appended($argc), keyed($argc), added($argc), text($argc), whole($argc);
"#;
    for_each_target(source, |target, module| {
        for name in ["appended", "keyed", "added", "text"] {
            assert_eq!(element_reads(function(module, name)), [PhpType::Mixed], "{target}: {name}");
        }
        for name in ["added", "text", "whole"] {
            assert_eq!(function(module, name).return_php_type, PhpType::Mixed, "{target}: {name}");
        }
    });
}

/// Loops that copy or sum numbers keep raw reads and raw arrays, also under an `@` beside a
/// float, and a plain int accessor returns a raw int.
#[test]
fn numeric_loops_and_int_accessors_stay_unboxed() {
    let source = r#"<?php
function copied(int $n) { $a = [1.5, 2.5]; $q = [0.5]; for ($i = 0; $i < $n; $i++) { $q[] = $a[$i]; } return count($q); }
function summed(int $n) { $a = [1.5, 2.5]; $s = 0.0; for ($i = 0; $i < $n; $i++) { $s += $a[$i] * 2; } return $s; }
function quiet(int $n) { $a = [1.5, 2.5]; $s = 0.0; for ($i = 0; $i < $n; $i++) { $s = $s + @$a[$i]; } return $s; }
function cell(int $i) { $a = [1, 2]; return $a[$i]; }
echo copied($argc), summed($argc), quiet($argc), cell($argc);
"#;
    for_each_target(source, |target, module| {
        for name in ["copied", "summed", "quiet"] {
            assert_eq!(element_reads(function(module, name)), [PhpType::Float], "{target}: {name}");
        }
        assert_eq!(literal_element(function(module, "copied")), Some(PhpType::Float), "{target}");
        assert_eq!(function(module, "cell").return_php_type, PhpType::Int, "{target}");
    });
}

/// A closure returning an element directly takes the element's type, as a named function does.
#[test]
fn closure_element_returns_take_the_element_type() {
    let source = r#"<?php
$f = [1.5]; $s = ["x"]; $i = [1]; $r = [[1]];
$a = fn(int $floats) => $f[$floats]; $b = fn(int $strings) => $s[$strings];
$c = fn(int $ints) => $i[$ints]; $d = fn(int $rows) => $r[$rows];
var_dump($a(0), $b(0), $c(0), $d(0));
"#;
    for_each_target(source, |target, module| {
        let mut seen = 0;
        for closure in &module.closures {
            let expected = match closure.params.first().map(|param| param.name.as_str()) {
                Some("floats") => PhpType::Mixed,
                Some("strings") => PhpType::Str,
                Some("ints") => PhpType::Int,
                Some("rows") => PhpType::Array(Box::new(PhpType::Int)),
                _ => continue,
            };
            assert_eq!(closure.return_php_type, expected, "{target}: {}", closure.name);
            seen += 1;
        }
        assert_eq!(seen, 4, "{target}: closures inspected");
    });
}
