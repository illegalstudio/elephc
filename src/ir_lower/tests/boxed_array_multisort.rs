//! Purpose:
//! Regression coverage for declared PHP arrays lowered into two-array `array_multisort`.
//!
//! Called from:
//! - `crate::ir_lower::tests` through Rust's test harness.
//!
//! Key details:
//! - Declared array references remain boxed Mixed operands in EIR.
//! - Every supported target must select two cell COW operations and the boxed tandem sorter.

use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
use crate::types::PhpType;

/// Declared property arguments are rewritten to writable locals before backend COW selection.
#[test]
fn multisort_declared_properties_reach_lowered_receiver_slots_on_every_target() {
    let source = r#"<?php
class MultisortPropertySlots { public array $values = [3, 1, 2]; }
function sortPropertySlots(MultisortPropertySlots $holder): void {
    array_multisort($holder->values, $holder->values);
}
sortPropertySlots(new MultisortPropertySlots());
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "sortPropertySlots").unwrap();
        // 8a068d8fbd: a property operand takes the `__elephc_array_multisort` helper (the native
        // sorter is kept for two integer lists), which receives the marker and the list of
        // reference cells of both operands.
        let (call_index, call) = function.instructions.iter().enumerate().find(|(_, inst)| {
            inst.op == crate::ir::Op::Call && matches!(inst.immediate, Some(Immediate::Data(data))
                if module.data.function_names.get(data.as_raw() as usize)
                    .is_some_and(|name| name == "__elephc_array_multisort"))
        }).unwrap();
        assert_eq!(call.operands.len(), 2, "{name}");
        let references = function.instructions.iter().filter(|inst|
            inst.op == crate::ir::Op::InvokerRefArg).count();
        assert_eq!(references, 2, "{name}: both property operands are passed as reference cells");
        let property_writes = function.instructions[call_index + 1..]
            .iter()
            .filter(|inst| inst.op == Op::PropSet)
            .collect::<Vec<_>>();
        assert_eq!(property_writes.len(), 2, "{name}: both rewritten receivers are written back");
        for write in property_writes {
            let value = *write.operands.last().expect("property write value");
            assert_eq!(
                function.value(value).unwrap().php_type.codegen_repr(),
                PhpType::Mixed,
                "{name}: multisort writeback must preserve the declared PHP array cell",
            );
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Same-place concrete operands can each own a payload detached from final Mixed storage.
fn check_multisort_same_widened_local_retires_the_second_detached_payload(name: &str) {
    let source = r#"<?php
function sortWidenedTwice(string $source): void {
    $values = [];
    $other = [];
    eval($source);
    $values = [3, 1, 2];
    $other = [2, 3, 1];
    array_multisort($values, $values);
    array_multisort($values, $other);
    echo implode(",", $values);
}
sortWidenedTwice('return null; // ' . $argc);
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(name).unwrap(),
    );
    let function = module.functions.iter().find(|function| function.name == "sortWidenedTwice").unwrap();
    let calls = function.instructions.iter().filter(|inst| matches!(inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::ArrayMultisort)))
        | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { target: RuntimeFnId::ArrayMultisort, .. }))
    )).collect::<Vec<_>>();
    assert_eq!(calls.len(), 2, "{name}: same-place and distinct-place calls");
    let call = calls[0];
    assert_ne!(call.operands[0], call.operands[1], "{name}: two independent local reads");
    let mut slots = Vec::new();
    for value in &call.operands {
        let load = function.instructions.iter().find(|inst| inst.result == Some(*value)).unwrap();
        assert_eq!(load.op, crate::ir::Op::LoadLocal, "{name}");
        assert!(matches!(*load.result_php_type, crate::types::PhpType::Array(_)), "{name}");
        let Some(Immediate::LocalSlot(slot)) = load.immediate else { panic!("receiver slot"); };
        assert_eq!(function.locals[slot.as_raw() as usize].php_type.codegen_repr(), crate::types::PhpType::Mixed);
        slots.push(slot);
        assert!(!function.instructions.iter().any(|inst| {
            inst.op == crate::ir::Op::Release && inst.operands == [*value]
        }), "{name}: mutation transfers the detached lease instead of post-call releasing it");
    }
    assert_eq!(slots[0], slots[1], "{name}: both reads name the same widened local");
    let distinct = calls[1];
    assert_ne!(distinct.operands[0], distinct.operands[1], "{name}: distinct local reads");
    let distinct_slots = distinct.operands.iter().map(|value| {
        let load = function.instructions.iter().find(|inst| inst.result == Some(*value)).unwrap();
        assert_eq!(load.op, crate::ir::Op::LoadLocal, "{name}");
        let Some(Immediate::LocalSlot(slot)) = load.immediate else { panic!("receiver slot"); };
        assert_eq!(function.locals[slot.as_raw() as usize].php_type.codegen_repr(), crate::types::PhpType::Mixed);
        assert!(!function.instructions.iter().any(|inst| {
            inst.op == crate::ir::Op::Release && inst.operands == [*value]
        }), "{name}: each distinct mutation transfers its detached lease");
        slot
    }).collect::<Vec<_>>();
    assert_ne!(distinct_slots[0], distinct_slots[1], "{name}: distinct reads name separate widened locals");
    let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    let same_place = assembly.split("array_multisort_distinct_receivers").nth(1).unwrap();
    let same_place = same_place.split("array_multisort_receivers_ready").next().unwrap();
    assert!(same_place.contains("__rt_decref_any"), "{name}: retire the second detached payload before cache replacement");
}

/// Gives each target its own CI timeout while preserving every ownership assertion.
macro_rules! widened_multisort_target_test {
    ($name:ident, $target:literal) => {
        /// Checks same-place and distinct-place detached multisort ownership on one target.
        #[test]
        fn $name() { check_multisort_same_widened_local_retires_the_second_detached_payload($target); }
    };
}

widened_multisort_target_test!(multisort_same_widened_local_retires_second_payload_macos, "macos-aarch64");
widened_multisort_target_test!(multisort_same_widened_local_retires_second_payload_ios_device, "ios-arm64");
widened_multisort_target_test!(multisort_same_widened_local_retires_second_payload_ios_simulator, "ios-sim-arm64");
widened_multisort_target_test!(multisort_same_widened_local_retires_second_payload_linux_arm64, "linux-aarch64");
widened_multisort_target_test!(multisort_same_widened_local_retires_second_payload_linux_x86_64, "linux-x86_64");

/// Declared by-reference arrays reach the boxed multisort backend on every supported target.
#[test]
fn declared_array_multisort_uses_boxed_cow_and_tuple_comparison_on_every_target() {
    let source = r#"<?php
function sortRows(array &$primary, array &$secondary): bool {
    return array_multisort($primary, $secondary);
}
$primary = [2, 1, 2];
$secondary = ["z", "m", "a"];
sortRows($primary, $secondary);
"#;
    for name in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "sortRows")
            .expect("declared multisort wrapper");
        let calls = function
            .instructions
            .iter()
            .filter(|inst| {
                matches!(
                    inst.immediate,
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                        RuntimeFnId::ArrayMultisort,
                    )))
                        | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                            target: RuntimeFnId::ArrayMultisort,
                            ..
                        }))
                )
            })
            .count();
        assert_eq!(calls, 1, "{name}");

        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(
            assembly.matches("__rt_array_cell_ensure_unique").count(),
            2,
            "{name}"
        );
        assert_eq!(
            assembly.matches("__rt_mixed_sort_require_scalars").count(),
            2,
            "{name}"
        );
        assert!(assembly.contains("__rt_array_multisort_boxed"), "{name}");
        assert_eq!(assembly.matches("__rt_array_ensure_unique").count(), 2, "{name}: normalize payloads independently");
        assert!(assembly.contains("array_multisort_distinct_receivers"), "{name}: compare lvalues before COW");
        assert!(assembly.contains("_spl_value_error_class_id"), "{name}");
    }
}
