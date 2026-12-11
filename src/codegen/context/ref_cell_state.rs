//! Purpose:
//! Verifies native frame reference-state ownership across supported targets.
//!
//! Called from:
//! - The compiler unit tests after connecting Memoir to the target adapter.
//!
//! Key details:
//! - Counted retirement must publish the ordinary marker before releasing the cell.

use crate::codegen_support::{emit::Emitter, platform::Target};
use elephc_memoir::reference_cells::local_state::LocalState;

/// State one reaches the join without being rewritten, while counted provenance is retired.
#[test]
fn counted_release_preserves_the_ordinary_cell_marker_on_every_target() {
    for name in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        LocalState::new(24).emit_release_counted(&mut emitter, "release_done");
        let assembly = emitter.output();
        let branch = assembly
            .find(if name == "linux-x86_64" {
                "jbe release_done"
            } else {
                "b.ls release_done"
            })
            .unwrap();
        let marker = assembly
            .find(if name == "linux-x86_64" {
                "mov QWORD PTR [rbp - 24], r11"
            } else {
                "stur x10, [x29, #-24]"
            })
            .unwrap();
        let release = assembly.find("__rt_decref_any").unwrap();
        let done = assembly.find("release_done:").unwrap();
        assert!(
            branch < marker && marker < release && release < done,
            "{name}: {assembly}"
        );
        assert_eq!(
            assembly.matches(if name == "linux-x86_64" {
                "mov QWORD PTR [rbp - 24], r11"
            } else {
                "stur x10, [x29, #-24]"
            }).count(),
            1,
            "{name}: counted provenance must become the ordinary-cell marker"
        );
    }
}

/// A large alias-state destination keeps the loaded cell live while materializing its address.
#[test]
fn counted_alias_preserves_the_source_when_addressing_a_large_frame() {
    for (name, branch, publish, retain) in [
        ("linux-aarch64", "b.ls ordinary", "str x9, [x11]", "bl __rt_incref"),
        ("linux-x86_64", "jbe ordinary", "mov QWORD PTR [rbp - 320], r10", "call __rt_incref"),
    ] {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        LocalState::new(320).emit_alias(&mut emitter, Some(LocalState::new(24)), "ordinary", "done");
        let assembly = emitter.output();
        assert!(assembly.find(branch).unwrap() < assembly.find(publish).unwrap(), "{name}: {assembly}");
        assert!(assembly.find(publish).unwrap() < assembly.find(retain).unwrap(), "{name}: {assembly}");
        assert!(assembly.find(retain).unwrap() < assembly.find("ordinary:").unwrap(), "{name}: {assembly}");
    }
}
