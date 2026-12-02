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
        // `global $x` binds the global's own ref cell (`GlobalRefCell`, branch commit 7a0f5064d3),
        // which both the declaration and the `&` alias bind by pointer, so the alias names the
        // global's storage and never an uninitialized local. A compiled run prints `["updated"]`
        // as php does.
        let reference = function.instructions.iter().find(|inst| inst.op == Op::GlobalRefCell)
            .expect("the reference must name global storage");
        let Some(crate::ir::Immediate::GlobalName(name)) = reference.immediate else { panic!("{target}: missing global name"); };
        assert_eq!(module.data.global_names[name.as_raw() as usize], "shared", "{target}");
        assert!(function.instructions.iter().filter(|inst| inst.op == Op::BindRefCellPtr
            && inst.operands == [reference.result.unwrap()]).count() >= 1,
            "{target}: the declaration binds the global's cell by pointer");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        // The persistent global reference is the ref cell itself: it is retained when bound and
        // written through, instead of being republished after each store.
        assert!(assembly.contains("global_ref_cell_incref"), "{target}: stores must preserve persistent global references");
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
            // `global $x` binds the global's ref cell (branch commit 7a0f5064d3), so the return
            // reads it through `LoadRefCell`; the owner invariants below are unchanged.
            let global = function.instructions.iter()
                .find(|inst| matches!(inst.op, Op::LoadGlobal | Op::LoadRefCell))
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
