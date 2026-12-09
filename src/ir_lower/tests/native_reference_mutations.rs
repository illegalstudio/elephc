//! Purpose:
//! Verifies that native reference mutations reach live cells while observations own copies.
//!
//! Called from:
//! - The all-target EIR and emitter regression suite in CI.
//!
//! Key details:
//! - Raw cells select concrete writers and canonical cells select borrowed boxed writers.
//! - Later observations remain owned Mixed snapshots after both mutation paths merge.

use crate::ir::{Immediate, Op, Ownership, RuntimeCallTarget, ValueDef};

/// Final Mixed frame storage cannot rebox an append through a selected native array reference.
#[test]
fn native_reference_array_appends_keep_the_selected_payload_on_every_target() {
    let source = r#"<?php
function nativeMutationRawArray(array<mixed> &$items, string $code): void {
    eval($code); $items[] = 1;
}
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = super::lower_source_at_for_target(source,
            std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap());
        let function = module.functions.iter().find(|function| function.name == "nativeMutationRawArray").unwrap();
        let raw = function.instructions.iter().find(|inst| inst.op == Op::ArrayPush)
            .unwrap_or_else(|| panic!("{name}: raw native cells must retain their concrete append"));
        let receiver = function.value(raw.operands[0]).unwrap();
        assert!(matches!(receiver.php_type, crate::types::PhpType::Array(_)),
            "{name}: the raw arm cannot manufacture a boxed owner");
        let ValueDef::Instruction { inst, .. } = receiver.def else { panic!("{name}: raw receiver"); };
        assert_eq!(function.instruction(inst).unwrap().op, Op::LoadRefCell);
        assert_eq!(receiver.ownership, Ownership::Borrowed, "{name}: borrow the actual native payload");
        assert!(function.instructions.iter().any(|inst| inst.op == Op::MixedArrayAppend),
            "{name}: canonical cells must retain their live boxed append");
        crate::ir_lower::enable_native_reference_validation(&mut module).unwrap();
        crate::ir::validate_module(&module).unwrap();
    }
}

/// Append and indexed writes use live cells without changing subsequent value-copy semantics.
#[test]
fn native_reference_mutations_select_live_layouts_on_every_target() {
    let source = r#"<?php
function nativeMutationArray(int &$items, mixed $replacement): void {
    $items = $replacement; $items[] = 1; $items[1] = 2; echo gettype($items);
}
function nativeMutationString(string &$text, mixed $replacement): void {
    $text = $replacement; $text[1] = 'X'; echo ($text[2] = 'Y'), gettype($text);
}
function nativeMutationScalarOffset(int &$text, mixed $replacement): void {
    $text = $replacement; echo ($text[0] = 'Z');
}
function nativeMutationNested(int &$items, mixed $replacement): void {
    $items = $replacement; $items[0]['key'] = 3; $items[0]['key'] += 1; $items[0][] = 4;
}
function nativeMutationForeach(int &$items, mixed $replacement): void {
    $items = $replacement; foreach ($items as &$entry) { $entry = 5; } unset($entry);
}
function nativeMutationNullableForeach(?int &$items, mixed $replacement): void {
    $items = $replacement; foreach ($items as &$entry) { $entry = 5; } unset($entry);
}
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
            std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
        let function = module.functions.iter().find(|function| function.name == "nativeMutationArray").unwrap();
        // 8b8d93fdd6 guards the by-reference int parameter at entry: after `$items = $replacement`
        // the local is a known boxed cell, so no layout probe is emitted and the append below
        // reads the live canonical child directly (php -n output unchanged: [9,2], hXYlo, ...).
        assert!(function.instructions.iter().all(|inst| inst.immediate !=
            Some(Immediate::RuntimeCall(RuntimeCallTarget::ReferenceCellMutationLayout))),
            "{target}: a widened by-reference parameter is a known boxed cell, so no layout probe");
        assert!(function.instructions.iter().any(|inst| inst.op == Op::MixedArrayAppend),
            "{target}: the append must reach the boxed cell through the live boxed writer");
        assert!(function.instructions.iter().all(|inst| inst.op != Op::ArrayPush),
            "{target}: no concrete raw-array append may remain once the cell is boxed");
        let append = function.instructions.iter().find(|inst| inst.op == Op::MixedArrayAppend).unwrap();
        let receiver = function.value(append.operands[0]).unwrap();
        let ValueDef::Instruction { inst, .. } = receiver.def else { panic!("{target}: append receiver"); };
        assert_eq!(function.instruction(inst).unwrap().op, Op::LoadRefCell,
            "{target}: append must mutate the live canonical child");
        assert_eq!(receiver.ownership, Ownership::Borrowed, "{target}: mutation cannot consume the child");
        // The fixture's parameters are all widened to boxed cells (8b8d93fdd6), which are read in
        // place: no detached by-value observation is left to own a copy, and any that a future
        // lowering adds must own it, which the check below pins.
        assert!(module.functions.iter().flat_map(|function| &function.instructions)
            .filter(|inst| inst.op == Op::LoadRefCellValue)
            .all(|inst| inst.result_ownership == Ownership::Owned),
            "{target}: a string predicate must never relabel an owning snapshot as borrowed");
        crate::ir_lower::enable_native_reference_validation(&mut module).unwrap();
        crate::ir::validate_module(&module).unwrap();
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: native mutation layout: {error:?}"));
    }
}
