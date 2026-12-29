//! Purpose:
//! Checks the merge storage chosen for property reads whose receiver class is unknown.
//!
//! Called from:
//! - The AST-to-EIR regression suite.
//!
//! Key details:
//! - The read lowers to a boxed `Mixed` result, so a hidden merge slot of any scalar type would
//!   cast its payload. The property's `int` default must not influence that slot.

use crate::ir::LocalKind;
use crate::types::PhpType;

/// Named and runtime-named reads on an untyped parameter merge through a boxed slot everywhere.
#[test]
fn untyped_receiver_property_merges_use_boxed_storage_on_all_targets() {
    let source = r#"<?php
class MergeSlot { public $n = 0; }
function besideNull($m) { return $m === null ? null : $m->n; }
function besideInt($m) { return $m ? $m->n : 5; }
function runtimeName($m, $p) { return $m ? $m->$p : 5; }
$slot = new MergeSlot();
$slot->n = "abc";
echo besideNull($slot), besideInt($slot), runtimeName($slot, "n");
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["besideNull", "besideInt", "runtimeName"] {
            let function = module.functions.iter().find(|function| function.name == name).unwrap();
            let merges: Vec<_> = function.locals.iter()
                .filter(|local| local.kind != LocalKind::PhpLocal)
                .map(|local| local.php_type.codegen_repr())
                .collect();
            assert!(!merges.is_empty(), "{target}: {name} must merge through a hidden slot");
            assert!(merges.iter().all(|ty| *ty == PhpType::Mixed),
                "{target}: {name} merge slots must stay boxed, got {merges:?}");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// A `mixed` writer gives untyped instance and static slots boxed storage despite scalar defaults,
/// while a slot that only ever takes integers keeps its unboxed one.
#[test]
fn mixed_writes_widen_scalar_default_property_slots() {
    let source = r#"<?php
class WidenedSlot { public $n = 0; public $count = 0; public static $shared = 0; }
function store($v) {
    $target = new WidenedSlot();
    $target->n = $v;
    $target->count = 3;
    WidenedSlot::$shared = $v;
    return $target;
}
foreach (["abc", 1.5] as $v) { echo store($v)->n; }
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::detect_host(),
    );
    let class = &module.class_infos["WidenedSlot"];
    let slot = |name: &str| class.properties.iter().find(|(slot, _)| slot == name).unwrap().1.clone();
    assert_eq!(slot("n"), PhpType::Mixed);
    assert_eq!(slot("count"), PhpType::Int);
    assert_eq!(class.static_properties[0].1, PhpType::Mixed);
}
