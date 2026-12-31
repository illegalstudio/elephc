//! Purpose:
//! Pins the storage EIR gives an inferred function or closure return type.
//!
//! Called from:
//! - The AST-to-EIR unit test suite.
//!
//! Key details:
//! - Every supported target is lowered, because the return type decides each target's return ABI.
//! - A boxed return carries values of different types; a recursive string function must stay
//!   unboxed even though its self-call has only a provisional `int` type while it is checked.

use crate::codegen::platform::Target;
use crate::types::PhpType;
use std::path::Path;

/// Lowers `source` for every supported target and passes each function's name and return type
/// to `check`, which returns true for the functions it recognized.
fn check_returns(source: &str, expected: usize, check: impl Fn(&str, &PhpType) -> bool) {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let checked = module.functions.iter().chain(&module.closures)
            .filter(|function| check(&function.name, &function.return_php_type))
            .count();
        assert_eq!(checked, expected, "{name}: functions inspected");
    }
}

/// Returns of different scalar types are boxed, and a returned self-call adds no type.
#[test]
fn inferred_function_returns_box_only_real_disagreements() {
    let source = r#"<?php
function mixed_pair(int $n) { if ($n > 1) { return 3; } return "none"; }
function pad(string $x) { if (strlen($x) > 2) { return $x; } return pad($x . "a"); }
function half(int $n) { if ($n > 2) { return 1.5; } return half($n + 1); }
echo mixed_pair($argc), pad("z"), half(0);
"#;
    check_returns(source, 3, |name, ty| {
        let expected = match name {
            "mixed_pair" => PhpType::Mixed,
            "pad" => PhpType::Str,
            "half" => PhpType::Float,
            _ => return false,
        };
        assert_eq!(ty.codegen_repr(), expected, "{name}");
        true
    });
}

/// A recursive self-call nested in a returned ternary, `match` or `??` keeps the base-case
/// string return unboxed instead of widening the whole return to `mixed` (#3322).
#[test]
fn nested_recursive_self_call_keeps_the_base_case_string() {
    let source = r#"<?php
function pick(int $n) { return $n == 0 ? "z" : pick($n - 1); }
function pickMatch(int $n) { return match ($n) { 0 => "z", default => pickMatch($n - 1) }; }
function pickCoalesce(int $n) { $base = [0 => "z"]; return $base[$n] ?? pickCoalesce(0); }
var_dump(pick(2), pickMatch(2), pickCoalesce(2));
"#;
    check_returns(source, 3, |name, ty| {
        let expected = match name {
            "pick" | "pickMatch" | "pickCoalesce" => PhpType::Str,
            _ => return false,
        };
        assert_eq!(ty.codegen_repr(), expected, "{name}");
        true
    });
}

/// A closure returning `$x++` on a captured or parameter float never returns an int slot.
#[test]
fn closure_step_returns_follow_the_operand_storage() {
    let source = r#"<?php
function go() { $x = 1.5; $f = function () use (&$x) { return $x++; }; var_dump($f()); }
go();
$g = fn(float $v) => --$v;
var_dump($g(2.5));
"#;
    check_returns(source, 2, |name, ty| {
        if !name.contains("closure") {
            return false;
        }
        assert!(matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Float), "{name}: {ty:?}");
        true
    });
}
