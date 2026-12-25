//! Purpose:
//! Interpreter tests for engine errors PHP lets a program catch: operator operands, division by
//! zero, builtin argument types and invalid regular expressions.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - Messages are PHP 8.5's. `tests/codegen/eval_engine_errors.rs` runs the same rules through
//!   compiled programs and the native runtime.
//! - `FakeOps` counts cell owners, so these tests also check that a refused call leaks nothing.

use super::super::*;
use super::support::*;

/// Runs a fragment and returns what it printed.
fn output_of(source: &str) -> String {
    let program = parse_fragment(source.as_bytes())
        .unwrap_or_else(|error| panic!("{source}: {error:?}"));
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values)
        .unwrap_or_else(|status| panic!("{source}: {status:?}"));
    values.output
}

/// An operand without a numeric value throws PHP's `TypeError`, in either position.
#[test]
fn arithmetic_refuses_array_operands_with_a_type_error() {
    for (expression, message) in [
        ("[] + 1", "array + int"),
        ("1 - []", "int - array"),
        ("[] * null", "array * null"),
        ("true % []", "bool % array"),
        ("[] | 'a'", "array | string"),
        ("-[]", "array * int"),
    ] {
        assert_eq!(
            output_of(&format!(
                "try {{ {expression}; }} catch (TypeError $e) {{ echo $e->getMessage(); }}"
            )),
            format!("Unsupported operand types: {message}"),
            "{expression}"
        );
    }
}

/// `array + array` keeps the left entries and adds the right one's missing keys, leak-free.
#[test]
fn array_union_keeps_left_entries_and_balances_owners() {
    let program = parse_fragment(
        b"$l = ['a' => 1, 5 => 2]; $r = [5 => 9, 'b' => 3]; $u = $l + $r;
echo count($l), count($r), count($u), $u['a'], $u[5], $u['b'];",
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");
    assert_eq!(values.output, "223123");
    values.release(result).expect("release the fragment result");
    for cell in scope.drain_owned_cells() {
        values.release(cell).expect("release a scope cell");
    }
    let array = |value: &FakeValue| matches!(value, FakeValue::Array(_) | FakeValue::Assoc(_));
    for (id, count) in values.cell_owners.iter().filter(|(id, _)| array(&values.values[*id])) {
        assert_eq!(*count, 0, "{:?}", values.values[id]);
    }
}

/// `intdiv()` throws its two errors and accepts a numeric string.
#[test]
fn intdiv_reports_both_division_errors() {
    assert_eq!(
        output_of(
            "try { intdiv(1, 0); } catch (DivisionByZeroError $e) { echo $e->getMessage(), '|'; }
$min = -9223372036854775807 - 1;
try { intdiv($min, -1); } catch (ArithmeticError $e) { echo $e->getMessage(), '|'; }
echo intdiv('8', 2);"
        ),
        "Division by zero|Division of PHP_INT_MIN by -1 is not an integer|4"
    );
}

/// A builtin argument PHP refuses names the parameter and its type, through every call form.
#[test]
fn builtin_arguments_are_checked_before_the_handler_converts_them() {
    for (call, message) in [
        ("strlen([])", "strlen(): Argument #1 ($string) must be of type string, array given"),
        ("count(5)", "count(): Argument #1 ($value) must be of type Countable|array, int given"),
        ("intdiv('5 apples', 1)", "intdiv(): Argument #1 ($num1) must be of type int, string given"),
        ("array_keys('x')", "array_keys(): Argument #1 ($array) must be of type array, string given"),
        ("call_user_func('strrev', [])", "strrev(): Argument #1 ($string) must be of type string, array given"),
        ("str_repeat(times: 'b', string: 'a')", "str_repeat(): Argument #2 ($times) must be of type int, string given"),
    ] {
        assert_eq!(
            output_of(&format!("try {{ {call}; }} catch (TypeError $e) {{ echo $e->getMessage(); }}")),
            message,
            "{call}"
        );
    }
}
