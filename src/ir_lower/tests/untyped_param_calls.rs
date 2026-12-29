//! Purpose:
//! Pins the argument storage of calls to functions with untyped by-value parameters.
//!
//! Called from:
//! - The AST-to-EIR unit test module.
//!
//! Key details:
//! - The callee receives such a parameter as a boxed Mixed cell whatever type the checker
//!   specialized it to, so no call site may convert an argument to the specialized type.

use crate::ir::{Op, PhpTypePredicate};

/// Lowers a recursive walk called with `outer` and checks how the recursive call passes `$v`.
///
/// `call` is the recursive call expression. Every target must forward the element's box: an
/// unbox to the outer call's array type, or a cast to its string, corrupts the other elements.
fn verify_recursive_argument(target: &str, outer: &str, call: &str) {
    let source = format!(
        "<?php function walk($a): int {{ if (!is_array($a)) {{ return 0; }} $m = 0; $f = 'walk'; \
         foreach ($a as $v) {{ $m += {call}; }} return $m + 1; }} echo walk({outer});"
    );
    let module = super::lower_source_at_for_target(
        &source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let walk = module.functions.iter().find(|function| function.name == "walk").unwrap();
    assert!(walk.instructions.iter().any(|inst| inst.op == Op::TypePredicate
        && inst.immediate == Some(crate::ir::Immediate::TypePredicate(PhpTypePredicate::Array))));
    assert!(
        !walk.instructions.iter().any(|inst| matches!(inst.op, Op::MixedUnbox | Op::MixedCastString | Op::Cast)),
        "{target}: walk({outer}) must forward the boxed element through {call}",
    );
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
}

/// Checks list, hash and string outer calls through direct and variable-name recursion.
fn verify_recursive_arguments(target: &str) {
    for outer in ["[[$argc]]", "['a' => [$argc], $argc]", "'x' . $argc"] {
        for call in ["walk($v)", "$f($v)"] {
            verify_recursive_argument(target, outer, call);
        }
    }
}

supported_target_cases!(recursive_untyped_arguments, verify_recursive_arguments);
