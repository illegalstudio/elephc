//! Purpose:
//! Checks that the peephole drops the `/`, `%` and `**` array-operand guard once no operand can
//! hold an array, and keeps it while one still may.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Fixtures are lowered from PHP and optimized like the pipeline does, so the guard meets
//!   the real shapes: a boxed loop counter, a forwarded checked product, a `mixed` parameter.
//! - Runtime-unknown values (`$argc`, parameters) keep the AST optimizer from folding them.

use std::path::Path;

use crate::ir::{Function, Op};

/// Lowers and optimizes one fixture, returning the named user function.
fn optimized(source: &str, name: &str) -> Function {
    let mut module = crate::ir_lower::tests::lower_source_at_for_target(
        source,
        Path::new("main.php"),
        Path::new("."),
        crate::codegen::platform::Target::parse("linux-x86_64").unwrap(),
    );
    crate::ir_passes::optimize_module(&mut module);
    module.functions.into_iter().find(|function| function.name == name).unwrap()
}

/// Counts the live operator guards of a function.
fn guards(function: &Function) -> usize {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|id| function.instructions[id.as_raw() as usize].op == Op::MixedOperatorGuard)
        .count()
}

/// A boxed counter written only by integer arithmetic never holds an array: `$i % 7` in the
/// loop must not call the guard entry on every iteration.
#[test]
fn a_numeric_loop_counter_drops_the_guard() {
    for body in ["$s += $i % 7;", "$s += $i / 2;", "$s += $i ** 2;"] {
        let source = format!(
            "<?php function run(int $n) {{ $s = 0; $i = $n - $n; \
             while ($i < $n) {{ {body} $i = $i + 1; }} return $s; }} echo run($argc * 9);"
        );
        let function = optimized(&source, "run");
        assert_eq!(guards(&function), 0, "{body}\n{}", crate::ir::print_function(&function));
    }
}

/// A checked product forwarded through a local is an int or a float, so its guard goes and
/// the checked-int sink can narrow the product as it did before the guard existed.
#[test]
fn a_forwarded_checked_product_drops_the_guard() {
    let function = optimized(
        "<?php function run(int $n) { $s = 0; for ($i = 0; $i < $n; $i++) { \
         $p = $i * 3; $s += $p % 11; } return $s; } echo run($argc * 9);",
        "run",
    );
    let text = crate::ir::print_function(&function);
    assert_eq!(guards(&function), 0, "{text}");
    assert!(text.contains("ichecked_numeric_chain_to_int"), "{text}");
}

/// A `mixed` parameter may hold an array, so its guard survives every pass.
#[test]
fn a_mixed_parameter_keeps_the_guard() {
    for operator in ["/", "%", "**"] {
        let source = format!(
            "<?php function f(mixed $a, int $n) {{ return $a {operator} $n; }} echo f($argc, 2);"
        );
        let function = optimized(&source, "f");
        assert_eq!(guards(&function), 1, "{operator}\n{}", crate::ir::print_function(&function));
    }
}
