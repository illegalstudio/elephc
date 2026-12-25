//! Purpose:
//! Checks that the shared object-to-string helpers ask the eval bridge before they use the
//! class-id `__toString` table, on every supported target.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - An eval class that extends a compiled one carries the parent's class id.
//! - The emitted text is also assembled for each target when `clang` is available.

use super::{arrays, strings, system};
use crate::codegen_support::{emit::Emitter, platform::{Arch, Target}};
use std::process::Command;

const TARGETS: [(&str, &str); 5] = [
    ("macos-aarch64", "arm64-apple-macos11"),
    ("ios-arm64", "arm64-apple-ios13.0"),
    ("ios-sim-arm64", "arm64-apple-ios13.0-simulator"),
    ("linux-aarch64", "aarch64-linux-gnu"),
    ("linux-x86_64", "x86_64-linux-gnu"),
];

const PROBE: &str = "__elephc_eval_dynamic_object_has_to_string";
const TABLE: &str = "_class_tostring_ptrs";

/// Emits the four helpers that dispatch on the table, one assembly text each.
fn emit_helpers(target: Target, eval_bridge: bool) -> Vec<(&'static str, String)> {
    let emitters: [(&'static str, fn(&mut Emitter, bool)); 4] = [
        ("mixed_cast_string", arrays::emit_mixed_cast_string),
        ("sprintf_mixed_casts", strings::emit_sprintf_mixed_casts),
        ("unserialize", system::emit_unserialize),
        ("assertions", system::emit_assertions),
    ];
    emitters
        .into_iter()
        .map(|(name, emit)| {
            let mut emitter = Emitter::new(target);
            if target.arch == Arch::X86_64 {
                emitter.raw(".intel_syntax noprefix");
            }
            emitter.raw(".text");
            emit(&mut emitter, eval_bridge);
            (name, emitter.output())
        })
        .collect()
}

/// The bridge probe precedes the table read, and a runtime without eval never references it.
#[test]
fn object_string_helpers_probe_eval_before_the_class_table() {
    for (target_name, _) in TARGETS {
        let target = Target::parse(target_name).unwrap();
        for (helper, asm) in emit_helpers(target, true) {
            let probe = asm.find(PROBE).unwrap_or_else(|| panic!("{target_name} {helper}: no probe"));
            let table = asm.find(TABLE).unwrap_or_else(|| panic!("{target_name} {helper}: no table"));
            assert!(probe < table, "{target_name} {helper}: the table is read before the probe");
        }
        for (helper, asm) in emit_helpers(target, false) {
            assert!(!asm.contains(PROBE), "{target_name} {helper}: probe without the eval bridge");
        }
    }
}

/// The helpers assemble for every target with and without the eval bridge.
#[test]
fn object_string_helpers_assemble_on_all_targets() {
    if Command::new("clang").arg("--version").output().is_err() {
        eprintln!("clang unavailable: cross-assembly check skipped");
        return;
    }
    let scratch = std::env::temp_dir().join(format!("elephc-eval-tostring-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    for (target_name, triple) in TARGETS {
        for eval_bridge in [false, true] {
            for (helper, asm) in emit_helpers(Target::parse(target_name).unwrap(), eval_bridge) {
                let source = scratch.join(format!("{target_name}-{helper}-{eval_bridge}.s"));
                std::fs::write(&source, asm).unwrap();
                let output = Command::new("clang")
                    .args(["-target", triple, "-c"])
                    .arg(&source)
                    .arg("-o")
                    .arg(source.with_extension("o"))
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{target_name} {helper} eval={eval_bridge}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
    std::fs::remove_dir_all(&scratch).unwrap();
}
