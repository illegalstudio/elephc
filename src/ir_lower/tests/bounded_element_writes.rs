//! Purpose:
//! Verifies which keyed writes of integer arithmetic keep raw `array<int>` storage and which
//! widen the local to `mixed` elements.
//!
//! Called from:
//! - AST-to-EIR unit tests.
//!
//! Key details:
//! - Arithmetic bounded by a literal operand or a `for` counter cannot overflow: the array is
//!   never converted before the write and the element is a plain `int`.
//! - Any other `+`, `-` or `*` may promote to float, which only a boxed element holds.

use super::*;
use crate::ir::Op;
use crate::types::PhpType;

/// Returns whether every element write of the named function stores an `int` into an array that
/// still holds `int` elements.
fn writes_raw_integers(module: &crate::ir::Module, name: &str) -> bool {
    let function = module.functions.iter().find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"));
    let php_type = |value| function.value(value).expect("operand").php_type.codegen_repr();
    let int_array = PhpType::Array(Box::new(PhpType::Int));
    let mut writes = 0;
    for inst in &function.instructions {
        match inst.op {
            Op::ArraySet => {
                writes += 1;
                if php_type(inst.operands[0]) != int_array || php_type(inst.operands[2]) != PhpType::Int {
                    return false;
                }
            }
            Op::ArraySetMixedKey | Op::HashSet => return false,
            _ => {}
        }
    }
    assert!(writes > 0, "{name} writes no element");
    true
}

/// Range facts keep ordinary integer loops and masked arithmetic on raw `int` slots.
#[test]
fn bounded_arithmetic_keeps_integer_elements() {
    let module = lower_source(r#"<?php
function modulo(int $n) { $a = [3, 1, 2]; $a[0] = $n % 10 + 1; return $a; }
function literal_bound() { $a = [0, 0, 0, 0]; for ($i = 0; $i < 4; $i++) { $a[$i] = $i * 3 + 1; } return $a; }
function int_bound(int $n) { $a = array_fill(0, 9, 0); for ($i = 0; $i < $n; $i++) { $a[$i] = $i + 1; } return $a; }
function identity(int $n) { $a = array_fill(0, 9, 0); for ($i = 0; $i < $n; $i++) { $a[$i] = $i; } return $a; }
function nested() { $a = [0, 0, 0]; for ($r = 0; $r < 9; $r++) { for ($j = 0; $j < 3; $j++) { $a[$j] = $j + $r; } } return $a; }
echo count(modulo($argc)), count(literal_bound()), count(int_bound($argc)), count(identity($argc)), count(nested());
"#);
    for name in ["modulo", "literal_bound", "int_bound", "identity", "nested"] {
        assert!(writes_raw_integers(&module, name), "{name} must keep raw integer elements");
    }
}

/// Arithmetic without a bound, or a counter the loop can move, stores a boxed element.
#[test]
fn unbounded_arithmetic_widens_elements() {
    let module = lower_source(r#"<?php
function plain(int $n) { $a = [3, 1, 2]; $a[0] = $n + 1; return $a; }
function scaled(int $n) { $a = array_fill(0, 9, 0); for ($i = 0; $i < $n; $i++) { $a[$i] = $i * 2; } return $a; }
function moved(int $n) { $a = [0, 0, 0]; for ($i = 0; $i < 3; $i++) { $i += $n; $a[0] = $i + 1; } return $a; }
function inclusive(int $n) { $a = [0, 0, 0]; for ($i = 0; $i <= $n; $i++) { $a[0] = $i + 1; } return $a; }
echo count(plain($argc)), count(scaled($argc)), count(moved($argc)), count(inclusive($argc));
"#);
    for name in ["plain", "scaled", "moved", "inclusive"] {
        assert!(!writes_raw_integers(&module, name), "{name} must widen its elements");
    }
}
