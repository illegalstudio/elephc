//! Purpose:
//! Guards the return storage of functions without a return type whose result can be a `null` the
//! inferred type leaves out: a scalar is boxed, an array or object keeps its raw heap word.
//!
//! Called from:
//! - The AST-to-EIR library regression suite.
//!
//! Key details:
//! - The return storage is checked on every supported target, for functions and for methods.

use crate::ir::{IrHeapKind, IrType};

/// Every supported target: the storage choice precedes any target-specific lowering.
const TARGETS: [&str; 5] = [
    "macos-aarch64",
    "ios-arm64",
    "ios-sim-arm64",
    "linux-aarch64",
    "linux-x86_64",
];

/// Lowers `source` for every target and checks the return storage of the named function.
fn assert_return_storage(source: &str, name: &str, expected: IrType) {
    for target in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .chain(&module.class_methods)
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("{target}: {name} is lowered"));
        assert_eq!(function.return_type, expected, "{target}: {name} in {source}");
    }
}

/// An emptied `array_pop()` returned directly, through a local or through a call boxes an `int`.
#[test]
fn emptied_stack_results_are_boxed() {
    let boxed = IrType::Heap(IrHeapKind::Mixed);
    let pop = "function pop() { $s = [1]; array_pop($s); $x = array_pop($s); return $x; }";
    assert_return_storage(&format!("<?php {pop} echo pop() === null;"), "pop", boxed);
    assert_return_storage(
        &format!("<?php {pop} function outer(bool $b) {{ return $b ? pop() : 2; }} echo outer($argc > 1) === null;"),
        "outer",
        boxed,
    );
    assert_return_storage(
        "<?php class S { function pop() { $s = [1]; return array_shift($s); } } echo (new S)->pop() === null;",
        "S::pop",
        boxed,
    );
}

/// A plain `int` result, a declared one, and one whose `null` is replaced keep the raw register.
#[test]
fn results_without_a_hidden_null_stay_raw() {
    for body in ["return $n;", "$s = [$n]; $x = $s[0]; array_pop($s); return $x;"] {
        assert_return_storage(
            &format!("<?php function f(int $n) {{ {body} }} echo f($argc);"),
            "f",
            IrType::I64,
        );
    }
    assert_return_storage(
        "<?php function f(): int { $s = [1]; return array_pop($s); } echo f();",
        "f",
        IrType::I64,
    );
}

/// `?? null` over an array or an object keeps the raw heap word, whose null the checks test.
#[test]
fn container_results_keep_their_heap_word() {
    assert_return_storage(
        "<?php function f(int $n) { $s = [\"b\" => [$n]]; return $s[\"b\"] ?? null; } echo f($argc) === null;",
        "f",
        IrType::Heap(IrHeapKind::Array),
    );
    assert_return_storage(
        "<?php class C { public ?C $n = null; } function f(C $c) { return $c->n ?? null; } echo f(new C) === null;",
        "f",
        IrType::Heap(IrHeapKind::Object),
    );
}
