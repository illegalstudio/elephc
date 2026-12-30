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
        let reference = function.instructions.iter().find(|inst| inst.op == Op::AcquireGlobalRefCell)
            .expect("the reference must name global storage");
        let Some(crate::ir::Immediate::GlobalName(name)) = reference.immediate else { panic!("{target}: missing global name"); };
        assert_eq!(module.data.global_names[name.as_raw() as usize], "shared", "{target}");
        assert_eq!(reference.result_php_type, crate::types::PhpType::Pointer(None), "{target}");
        // The declaration has no local payload to promote, so the cell must be adopted before the
        // alias runs its idempotent promotion of an already bound local.
        let position = |op: Op| function.instructions.iter().position(|inst| inst.op == op);
        let adopted = position(Op::AdoptRefCellPtr).expect("the local must adopt the global's cell");
        assert!(position(Op::PromoteLocalRefCell).is_none_or(|promoted| adopted < promoted),
            "{target}: the global's cell must be bound before any promotion");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(assembly.contains("referenced_global_slot"), "{target}: stores must preserve persistent global references");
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

/// A `&$x` array element must share the global's symbol storage, in main and behind `global`,
/// and a superglobal, which no local is bound to, must reach its cell through a staged alias.
#[test]
fn global_array_reference_elements_share_the_symbol_on_all_targets() {
    let source = r#"<?php
function readShared(): mixed { global $shared; return $shared; }
function bindShared(): void { global $shared; $local = ["k" => &$shared]; $local["k"] = 2; }
function bindQuery(): void { $local = [&$_GET]; unset($_GET); echo count($local); }
function setShared(mixed &$value): void { $value = 42; }
$shared = $argc;
$name = 'setShared';
call_user_func_array($name, [&$shared]);
unset($shared);
bindShared();
bindQuery();
echo readShared();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["main", "bindShared", "bindQuery"] {
            let function = module.functions.iter()
                .find(|function| function.name == name || (name == "main" && function.flags.is_main)).unwrap();
            let cell = function.instructions.iter().find(|inst| inst.op == Op::AcquireGlobalRefCell)
                .expect("the element must bind the global's cell").result.unwrap();
            assert!(function.instructions.iter().any(|inst| inst.op == Op::AdoptRefCellPtr
                && inst.operands == [cell]), "{target}: {name} must own a lease on the symbol's cell");
        }
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(assembly.contains("global_reference_present"), "{target}: the cell is created on demand");
    }
}

/// Main binds, rebinds and detaches a shared global through its reference cell on every target.
#[test]
fn main_global_references_share_the_symbol_cell_on_all_targets() {
    let source = r#"<?php
function show() { global $x; echo $x; }
function inc(&$a) { $a += 2; }
function bump() { global $x; inc($x); }
$x = 0; inc($x); bump(); show();
$q = []; $q[0] = &$x; $y = 1; $x = &$y; unset($x); show();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let ops = |main: bool, name: &str, op: Op| {
            let function = module.functions.iter()
                .find(|function| if main { function.flags.is_main } else { function.name == name })
                .unwrap();
            function.instructions.iter().filter(|inst| inst.op == op).count()
        };
        assert_eq!(ops(true, "", Op::StoreGlobal), 0, "{target}: main must write through the cell");
        assert_eq!(ops(true, "", Op::AcquireGlobalRefCell), 2, "{target}: initial bind and unset");
        assert_eq!(ops(true, "", Op::BindGlobalRefCell), 1, "{target}: `$x = &$y`");
        assert_eq!(ops(false, "bump", Op::AcquireGlobalRefCell), 1, "{target}");
        assert_eq!(ops(false, "show", Op::AcquireGlobalRefCell), 0, "{target}: a plain read keeps LoadGlobal");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(assembly.contains("global_reference_present"), "{target}: the cell is created on demand");
    }
}
