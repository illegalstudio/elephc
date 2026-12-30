//! Purpose:
//! Guards the frame storage of a loop-carried scalar or object local: raw unless the loop may
//! store `null`.
//!
//! Called from:
//! - The AST-to-EIR library regression suite.
//!
//! Key details:
//! - Storage is checked before optional optimization on every supported target.
//! - A value a guard proved non-null, and arithmetic typed `mixed` only for its float overflow,
//!   are not null stores.

use crate::ir::{Function, Immediate, IrHeapKind, IrType, Op};

/// Every supported target: the storage choice precedes any target-specific lowering.
const TARGETS: [&str; 5] = [
    "macos-aarch64",
    "ios-arm64",
    "ios-sim-arm64",
    "linux-aarch64",
    "linux-x86_64",
];

/// Returns the representations `probe`'s parameter `$x` is loaded in, in instruction order.
fn x_loads(function: &Function) -> Vec<IrType> {
    let slot = function
        .locals
        .iter()
        .find(|local| local.name.as_deref() == Some("x"))
        .expect("$x has a slot")
        .id;
    function
        .instructions
        .iter()
        .filter(|inst| {
            inst.op == Op::LoadLocal && inst.immediate == Some(Immediate::LocalSlot(slot))
        })
        .map(|inst| inst.result_type)
        .collect()
}

/// Lowers a `probe` function for every target and checks that each `$x` load has type `expected`.
fn assert_x_loads(probe: &str, expected: IrType) {
    let source = format!(
        "<?php\nfunction next_int(int $k): ?int {{ return $k < 3 ? $k : null; }}\n{probe}\nprobe($argc);\n"
    );
    for target in TARGETS {
        let module = super::lower_source_at_for_target(
            &source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "probe")
            .expect("probe is lowered");
        let loads = x_loads(function);
        assert!(!loads.is_empty(), "{target}: no $x load in {probe}");
        assert!(
            loads.iter().all(|load| *load == expected),
            "{target}: $x loads {loads:?}, expected {expected:?} in {probe}"
        );
    }
}

/// A `?int` call result assigned in the body boxes `$x` before the condition reads it.
#[test]
fn nullable_store_boxes_the_loop_header_read() {
    assert_x_loads(
        "function probe(int $x) { $k = 0; while ($x !== null && $k++ < 9) { $x = next_int($k); } }",
        IrType::Heap(IrHeapKind::Mixed),
    );
}

/// A loop whose stores are never `null` keeps `$x` an unboxed integer, also when the stored value
/// comes from a nullable local that a guard excluded `null` from.
#[test]
fn loops_that_never_store_null_keep_raw_storage() {
    for probe in [
        "function probe(int $x) { for ($k = 0; $k < 9; $k++) { echo $x; $x = $x % 7; } echo $x; }",
        "function probe(int $x) { $k = 0; while (($y = next_int($k++)) !== null) { echo $x; $x = $y; } echo $x; }",
        "function probe(int $x) { $k = 0; while ($k++ < 9) { $y = next_int($k); if ($y === null) { break; } echo $x; $x = $y; } echo $x; }",
    ] {
        assert_x_loads(probe, IrType::I64);
    }
}

/// Lowers a `probe(Node $x)` body and returns the `$x` loads for every target.
fn object_loads(body: &str) -> Vec<Vec<IrType>> {
    let source = format!(
        "<?php\nclass Node {{ public ?Node $next = null; }}\nfunction probe(Node $x) {{ {body} }}\nprobe(new Node);\n"
    );
    TARGETS
        .iter()
        .map(|target| {
            let module = super::lower_source_at_for_target(
                &source,
                std::path::Path::new("main.php"),
                std::path::Path::new("."),
                crate::codegen::platform::Target::parse(target).unwrap(),
            );
            let probe = module.functions.iter().find(|function| function.name == "probe");
            x_loads(probe.expect("probe is lowered"))
        })
        .collect()
}

/// A linked-list cursor is boxed before the condition reads it, so `!== null` tests its value.
#[test]
fn nullable_object_store_boxes_the_loop_header_read() {
    for step in ["$x->next", "$x->next ?? null"] {
        for loads in object_loads(&format!("while ($x !== null) {{ $x = {step}; }}")) {
            assert_eq!(loads.first(), Some(&IrType::Heap(IrHeapKind::Mixed)), "{step}");
        }
    }
}

/// An object local that the loop only replaces with other objects keeps its object pointer.
#[test]
fn object_loops_that_never_store_null_keep_the_pointer() {
    for loads in object_loads("for ($k = 0; $k < 9; $k++) { echo $x::class; $x = new Node; }") {
        assert!(!loads.is_empty());
        assert!(loads.iter().all(|load| *load == IrType::Heap(IrHeapKind::Object)), "{loads:?}");
    }
}
