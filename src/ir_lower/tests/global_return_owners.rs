//! Purpose:
//! Preserves independent owners for values returned from mutable global storage.
//!
//! Called from:
//! - The AST-to-EIR ownership unit suite on every supported target.
//!
//! Key details:
//! - Mixed cells detach from the global; array payloads retain a separate caller lease.

use crate::ir::{Op, Ownership};

/// A function-local reference must borrow its global symbol, never an uninitialized local.
#[test]
fn named_global_aliases_use_global_addresses_on_all_targets() {
    let source = r#"<?php
$shared = json_decode('[1,2]', true);
function aliasGlobal(mixed $replacement): mixed {
    global $shared;
    $alias =& $shared;
    $alias = $replacement;
    return $shared;
}
echo json_encode(aliasGlobal(['updated']));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "aliasGlobal").unwrap();
        let reference = function.instructions.iter().find(|inst| inst.op == Op::LoadGlobalRefCell)
            .expect("the reference must name global storage");
        let Some(crate::ir::Immediate::GlobalName(name)) = reference.immediate else { panic!("{target}: missing global name"); };
        assert_eq!(module.data.global_names[name.as_raw() as usize], "shared", "{target}");
        assert_eq!(reference.result_php_type, crate::types::PhpType::Pointer(None), "{target}");
        assert!(!function.instructions.iter().any(|inst| inst.op == Op::PromoteLocalRefCell),
            "{target}: the global declaration has no local payload to promote");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(assembly.contains("global_reference_publish"), "{target}: stores must preserve persistent global references");
    }
}

/// Global reads cannot escape as borrowed results into an owning direct call.
#[test]
fn global_value_returns_acquire_independent_owners_on_all_targets() {
    let source = r#"<?php
$shared = json_decode('[1,2]', true);
$rows = [3, 4];
function returnGlobalMixed(): mixed { global $shared; return $shared; }
function returnGlobalRows(): array { global $rows; return $rows; }
$copy = returnGlobalMixed(); $rowCopy = returnGlobalRows();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["returnGlobalMixed", "returnGlobalRows"] {
            let function = module.functions.iter().find(|function| function.name == name).unwrap();
            let global = function.instructions.iter().find(|inst| inst.op == Op::LoadGlobal)
                .expect("the return must read global storage").result.unwrap();
            if name == "returnGlobalMixed" {
                assert!(function.instructions.iter().any(|inst| inst.op == Op::MixedClone && inst.operands == [global]),
                    "{target}: mutable global cells must detach before returning");
            }
            for block in &function.blocks {
                if let Some(crate::ir::Terminator::Return { value: Some(value) }) = &block.terminator {
                    assert_eq!(function.value(*value).unwrap().ownership, Ownership::Owned, "{target}: {name}");
                }
            }
        }
    }
}

/// A `&$x` array element must share the global's symbol storage, in main and behind `global`.
#[test]
fn global_array_reference_elements_share_the_symbol_on_all_targets() {
    let source = r#"<?php
function readShared(): mixed { global $shared; return $shared; }
function bindShared(): void { global $shared; $local = ["k" => &$shared]; $local["k"] = 2; }
function setShared(mixed &$value): void { $value = 42; }
$shared = $argc;
$name = 'setShared';
call_user_func_array($name, [&$shared]);
unset($shared);
bindShared();
echo readShared();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["main", "bindShared"] {
            let function = module.functions.iter()
                .find(|function| function.name == name || (name == "main" && function.flags.is_main)).unwrap();
            let address = function.instructions.iter().find(|inst| inst.op == Op::LoadGlobalRefCell)
                .expect("the element must bind the global symbol").result.unwrap();
            assert!(function.instructions.iter().any(|inst| inst.operands == [address]
                && inst.immediate == Some(crate::ir::Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ReferenceCellShareStorage))),
                "{target}: {name} must share the symbol through a managed cell");
        }
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        for expected in ["__rt_reference_cell_retain_mixed", "global_reference_detached", "global_reference_publish"] {
            assert!(assembly.contains(expected), "{target}: missing {expected}");
        }
    }
}

/// A top-level user sort captures the global's symbol, never the unused frame slot of its name.
#[test]
fn user_sorts_capture_the_program_global_symbol_on_all_targets() {
    for sort in ["usort", "uasort", "uksort"] {
        let source = format!(r#"<?php
function readSorted() {{ global $items; echo count($items); }}
$items = [1, "b"];
{sort}($items, fn($a, $b) => $b <=> $a);
readSorted();
"#);
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let module = super::lower_source_at_for_target(
                &source, std::path::Path::new("main.php"), std::path::Path::new("."),
                crate::codegen::platform::Target::parse(target).unwrap(),
            );
            let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
            let address = main.instructions.iter().find(|inst| inst.op == Op::LoadGlobalRefCell)
                .expect("the receiver must name global storage").result.unwrap();
            assert!(main.instructions.iter().any(|inst| inst.operands == [address]
                && inst.immediate == Some(crate::ir::Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ReferenceCellShareStorage))),
                "{target}: {sort} must share the symbol through a managed cell");
            assert!(!main.instructions.iter().any(|inst| inst.op == Op::PromoteLocalRefCell),
                "{target}: {sort} must not promote the global's frame slot");
            crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        }
    }
}

/// Top-level references join or rebind the global's symbol, never the frame slot of its name.
#[test]
fn main_references_bind_the_program_global_symbol_on_all_targets() {
    let source = r#"<?php
function readShared() { global $shared; echo json_encode($shared); }
$shared = [1, "b"];
$alias = &$shared;
foreach ($shared as &$value) { $value = 2; }
unset($value);
array_push($shared, 3);
$local = 5;
$shared = &$local;
readShared();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
        assert!(main.instructions.iter().filter(|inst| inst.op == Op::LoadGlobalRefCell).count() >= 2,
            "{target}: the assignment and the loop must each name global storage");
        assert_eq!(main.instructions.iter().filter(|inst| inst.op == Op::BindGlobalReference).count(), 1,
            "{target}: only the global on the left of =& is rebound");
        for inst in main.instructions.iter().filter(|inst| inst.op == Op::PromoteLocalRefCell) {
            let slot = match inst.immediate {
                Some(crate::ir::Immediate::LocalSlot(slot))
                | Some(crate::ir::Immediate::LocalSlotPair { first: slot, .. }) => slot,
                _ => panic!("{target}: promotion without a slot"),
            };
            assert_ne!(main.locals[slot.as_raw() as usize].name.as_deref(), Some("shared"),
                "{target}: the global's frame slot holds no value to promote");
        }
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        for expected in ["__rt_reference_cell_promote_mixed", "global_reference_receiver_payload"] {
            assert!(assembly.contains(expected), "{target}: missing {expected}");
        }
    }
}
