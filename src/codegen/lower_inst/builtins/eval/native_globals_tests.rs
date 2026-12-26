//! Purpose:
//! Verifies that generated code shares program-global storage with the interpreter on every ABI.
//!
//! Called from:
//! - The target-independent eval emitter regression suite in CI.
//!
//! Key details:
//! - Only emitted assembly is inspected; `tests/codegen/eval/native_global_writes.rs` runs it.

use crate::codegen::platform::Target;

/// Every supported target, by its command-line name.
const TARGETS: [&str; 5] = ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

/// Lowers one program and returns its user assembly for a target.
fn user_assembly(source: &str, target: Target) -> String {
    let module = crate::ir_lower::tests::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
    );
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap()
}

/// A runtime fragment binds the value and marker words of each global, including one that only a
/// method names, and reserves the second value word the reference protocol clears.
#[test]
fn runtime_eval_binds_program_global_storage_on_every_target() {
    let source = "<?php function setit() { global $q; $q = 'new'; } \
        class C { public function m() { global $only; $only = 1; } } \
        $q = 'old'; eval($argc > 0 ? 'setit();' : ''); echo $q;";
    for name in TARGETS {
        let target = Target::parse(name).unwrap();
        let assembly = user_assembly(source, target);
        assert!(assembly.contains(&target.extern_symbol("__elephc_eval_scope_bind_native_globals_v1")), "{name}");
        for global in ["q", "only"] {
            let value = crate::names::ir_global_symbol(global);
            let written = crate::names::ir_global_written_symbol(global);
            assert!(assembly.contains(&format!(".quad {value}\n    .quad {written}\n")), "{name}: ${global}");
            assert!(assembly.contains(&format!(".comm {value}, 16")), "{name}: ${global} reserves both words");
        }
    }
}

/// Compiled `unset` leaves a reference set only where one can exist.
#[test]
fn unset_detaches_references_only_with_the_interpreter_on_every_target() {
    let unset = "<?php function un() { unset($GLOBALS['q']); } $q = $argc; un();";
    for name in TARGETS {
        let target = Target::parse(name).unwrap();
        assert!(!user_assembly(unset, target).contains("global_unset_unbound"), "{name}");
        let with_eval = format!("{unset} eval($argc > 0 ? '$a = &$q;' : '');");
        assert!(user_assembly(&with_eval, target).contains("global_unset_unbound"), "{name}");
    }
}
