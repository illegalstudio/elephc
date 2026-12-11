//! Purpose:
//! Checks owner retirement after control-flow merges with conditional assignments.
//!
//! Called from:
//! - The AST-to-EIR lowering unit suite.
//!
//! Key details:
//! - Definite initialization is not required for a frame slot to hold an owner.
//! - Every supported target must publish the replacement before retiring the previous occupant.

use crate::ir::{Immediate, Op};

/// Future eval boxing preserves earlier scalar retirement while concrete scalar slots stay free of cleanup.
fn verify_future_eval_boxing_preserves_earlier_scalar_cleanup(name: &str) {
    let source = r#"<?php
function concreteScalarOverwrite(bool $flag): bool { $flag = false; return $flag; }
$flag = $argc > 0;
unset($flag);
$source = $argc > 0 ? 'echo (int)isset($flag);' : '';
eval($source);
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(name).unwrap(),
    );
    let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
    let slot = main.locals.iter().find(|local| local.name.as_deref() == Some("flag")).unwrap();
    assert_eq!(slot.php_type.codegen_repr(), crate::types::PhpType::Mixed, "{name}");
    assert!(main.instructions.iter().any(|inst|
        (inst.op == Op::ReleaseLocalSlot || inst.replaces_local_owner())
            && inst.immediate == Some(Immediate::LocalSlot(slot.id))),
        "{name}: unset must retire the earlier boxed boolean");
    let concrete = module.functions.iter().find(|function| function.name == "concreteScalarOverwrite").unwrap();
    assert!(!concrete.instructions.iter().any(|inst|
        inst.op == Op::ReleaseLocalSlot || inst.replaces_local_owner()),
        "{name}: final scalar storage has no deferred release");
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
}

supported_target_cases!(future_eval_boxing_preserves_earlier_scalar_cleanup_on_all_targets, verify_future_eval_boxing_preserves_earlier_scalar_cleanup);

/// One fresh concat copy suffices when publishing it over a previous local.
#[test]
fn replacing_string_local_persists_each_rhs_once() {
    let source = r#"<?php
function renderKeys(int $count): void {
    $key = '';
    for ($i = 0; $i < $count; $i++) {
        $key = 'p' . $i;
        echo $key;
    }
}
renderKeys($argc);
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse("linux-x86_64").unwrap(),
    );
    let function = module.functions.iter().find(|function| function.name == "renderKeys").unwrap();
    let rhs = function.instructions.iter()
        .find(|inst| inst.op == Op::StrConcat).and_then(|inst| inst.result).unwrap();
    assert_eq!(function.instructions.iter()
        .filter(|inst| inst.op == Op::Acquire && inst.operands.as_slice() == [rhs]).count(), 1);
}

/// Boxed arithmetic retires the source lease after acquire and before replacing the slot.
fn verify_boxed_numeric_overwrite_needs_no_source_owner(target: &str) {
    let source = r#"<?php
function overwriteTotal(mixed $value, int $increment): mixed {
    $value += $increment;
    $value += $increment;
    return $value;
}
echo overwriteTotal($argc, 3);
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let function = module.functions.iter().find(|function| function.name == "overwriteTotal").unwrap();
    assert_eq!(function.instructions.iter().filter(|inst| inst.op == Op::MixedNumericBinop).count(), 2);
    assert!(!function.instructions.iter().any(|inst| inst.op == Op::PushCallOperandOwner));
    let mut replacements = 0;
    for block in &function.blocks {
        let instructions: Vec<_> = block.instructions.iter()
            .map(|&id| function.instruction(id).unwrap())
            .collect();
        for (index, store) in instructions.iter().enumerate() {
            if store.op != Op::StoreLocal || !store.replaces_local_owner() {
                continue;
            }
            replacements += 1;
            let acquire = instructions[index - 2];
            let release = instructions[index - 1];
            assert_eq!(acquire.op, Op::Acquire);
            assert_eq!(store.operands.as_slice(), &[acquire.result.unwrap()]);
            assert_eq!(release.op, Op::Release);
            assert_eq!(release.operands, acquire.operands);
        }
    }
    assert_eq!(replacements, 2);
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
}

supported_target_cases!(boxed_numeric_overwrite_needs_no_source_owner_on_every_target, verify_boxed_numeric_overwrite_needs_no_source_owner);

/// A later conditional store retires the slot initialized only by an earlier conditional.
#[test]
fn overlapping_conditionals_retire_local_slots_on_all_targets() {
    let source = r#"<?php
function conditional_owner(int $flags): void {
    if (($flags & 1) !== 0) { $text = str_repeat('a', 80); }
    if (($flags & 2) !== 0) { $text = str_repeat('b', 90); }
    if ($flags !== 0) { echo $text; }
}
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "conditional_owner").unwrap();
        let slot = function.locals.iter().find(|local| local.name.as_deref() == Some("text")).unwrap().id;
        let stores = function.blocks.iter().flat_map(|block| {
            block.instructions.iter().enumerate().filter_map(move |(index, id)| {
                let inst = function.instruction(*id).unwrap();
                (inst.op == Op::StoreLocal && inst.immediate == Some(Immediate::LocalSlot(slot)))
                    .then_some((block, index))
            })
        }).collect::<Vec<_>>();
        assert_eq!(stores.len(), 2, "{name}");
        let (block, index) = stores[1];
        assert!(function.instruction(block.instructions[index]).unwrap().replaces_local_owner(),
            "{name}: the first branch may already own a string in the shared slot");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}
