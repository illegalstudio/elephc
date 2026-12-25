//! Purpose:
//! Checks which Mixed operators get their operands guarded against an array's `TypeError`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A proven numeric operator must keep its unguarded shape: the loop passes and codegen's
//!   stack cells depend on it.

use std::path::Path;

use crate::ir::{Function, IrType, Op};

/// Lowers, optimizes and guards one fixture, returning the named user function.
fn guarded(source: &str, name: &str) -> Function {
    let mut module = crate::ir_lower::tests::lower_source_at_for_target(
        source,
        Path::new("main.php"),
        Path::new("."),
        crate::codegen::platform::Target::parse("linux-x86_64").unwrap(),
    );
    crate::ir_passes::optimize_module(&mut module);
    crate::ir_passes::guard_array_operator_operands(&mut module);
    module.functions.into_iter().find(|function| function.name == name).unwrap()
}

/// Counts the instructions of one opcode.
fn count(function: &Function, op: Op) -> usize {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|id| function.instructions[id.as_raw() as usize].op == op)
        .count()
}

/// A checked product beside a `mixed` parameter is published across the operator.
#[test]
fn a_computed_number_beside_a_mixed_value_is_pinned() {
    let function = guarded(
        "<?php function f(mixed $a, int $n): mixed { return $a + $n * 3; } echo f(1, $argc);",
        "f",
    );
    let text = crate::ir::print_function(&function);
    assert_eq!(count(&function, Op::PushCallOperandOwner), 1, "{text}");
    assert_eq!(count(&function, Op::PopCallOperandOwner), 1, "{text}");
}

/// The array guard of `/`, `%` and `**` publishes a checked product beside a `mixed` value
/// too, so the product is released when the guard throws.
#[test]
fn a_computed_number_beside_a_guarded_mixed_value_is_pinned() {
    for operator in ["/", "%", "**"] {
        let function = guarded(
            &format!(
                "<?php function f(mixed $a, int $n) {{ return $a {operator} ($n * 3); }} echo f(1, $argc);"
            ),
            "f",
        );
        let text = crate::ir::print_function(&function);
        assert_eq!(count(&function, Op::MixedOperatorGuard), 1, "{operator}\n{text}");
        assert_eq!(count(&function, Op::PushCallOperandOwner), 1, "{operator}\n{text}");
        assert_eq!(count(&function, Op::PopCallOperandOwner), 1, "{operator}\n{text}");
    }
}

/// A `?int` operand reaches the operator with its runtime tag.
#[test]
fn a_nullable_integer_beside_a_mixed_value_keeps_its_tag() {
    let function = guarded(
        "<?php function f(mixed $a, ?int $n): mixed { return $a + $n; } echo f(1, $argc);",
        "f",
    );
    let text = crate::ir::print_function(&function);
    let operator = function
        .instructions
        .iter()
        .find(|inst| inst.op == Op::MixedNumericBinop)
        .expect("mixed operator");
    assert_eq!(
        function.value(operator.operands[1]).unwrap().ir_type,
        IrType::TaggedScalar,
        "{text}"
    );
}

/// A sum of integers cannot meet an array, so neither the raw loop nor its fallback is pinned.
#[test]
fn a_numeric_accumulator_is_left_alone() {
    let function = guarded(
        r#"<?php
function total(int $n): mixed {
    $sum = 0;
    for ($i = 0; $i < $n; $i++) {
        $sum += $i * $i;
    }
    return $sum;
}
echo total($argc);
"#,
        "total",
    );
    let text = crate::ir::print_function(&function);
    assert!(text.contains("rawint.fast.header"), "{text}");
    assert_eq!(count(&function, Op::PushCallOperandOwner), 0, "{text}");
}
