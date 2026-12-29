//! Purpose:
//! Checks deferred overwrite cleanup when a loop promotes a local to a reference cell.
//!
//! Called from:
//! - The AST-to-EIR unit suite.
//!
//! Key details:
//! - All five targets must retire the payload on both raw and promoted predecessor paths.

use crate::codegen::platform::Target;
use crate::ir::{Immediate, Op};
use std::path::Path;

/// A back-edge promotion cannot turn a deferred payload retirement into a no-op.
#[test]
fn captured_loop_reinitialization_retires_raw_and_reference_payloads_on_every_target() {
    let source = r#"<?php
for ($i = 0; $i < 4; $i++) {
    $counter = 0;
    $increment = function() use (&$counter): void { $counter++; };
    $increment();
    echo $counter;
}
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        assert!(module.functions.iter().flat_map(|function| &function.instructions)
            .any(|inst| inst.op == Op::ReleaseLocalSlot), "{name}");
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(asm.contains("refcounted_writeback_release_ref_cell"),
            "{name}: reinitialization must retire the promoted cell's payload too");
        assert!(asm.contains("__rt_decref_mixed"), "{name}");
    }
}

/// Rebinding a name in a loop asks the representation flag before retiring its raw occupant.
#[test]
fn loop_rebinding_retires_only_a_raw_occupant_on_every_target() {
    let source = r#"<?php
function rebound(int $n) {
    $b = "b" . $n;
    for ($i = 0; $i < 3; $i++) { $r = &$b; unset($r); $r = "x" . $i; }
    return $b;
}
echo rebound($argc);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "rebound").unwrap();
        let alias = function.instructions.iter().position(|inst| inst.op == Op::AliasLocalRefCell)
            .expect("the loop binds an alias");
        let Some(Immediate::LocalSlotPair { first: target, .. }) = function.instructions[alias].immediate
            else { panic!("{name}: an alias names its slots") };
        let retirement = function.instructions[..alias].iter()
            .find(|inst| inst.immediate == Some(Immediate::LocalSlot(target)))
            .expect("the binding retires the previous iteration's value");
        assert_eq!(retirement.op, Op::ReleaseRawLocalSlot, "{name}");
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(asm.contains("raw_local_cleanup_done"), "{name}");
    }
}
