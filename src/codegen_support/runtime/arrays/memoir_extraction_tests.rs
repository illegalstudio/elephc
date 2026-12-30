//! Purpose:
//! Pins memory-helper assembly while implementation moves into the compiler-side Memoir crate.
//!
//! Called from:
//! - Focused compiler unit tests during memory subsystem extraction.
//!
//! Key details:
//! - Fingerprints include symbol bookkeeping as well as assembly text.
//! - Every supported target covers executable, PIC, recoverable-library and hosted modes.

use super::*;
use crate::codegen_support::{emit::Emitter, platform::Target};
use sha2::{Digest, Sha256};

// Initially captured before extraction. Updated for main's separate object-cycle count.
const BASELINE: [[&str; 6]; 3] = [
    [
        "29fab25ec1a82cea863074a32b106c930d9e767cddf98df24331526ce820a582",
        "6e0f9d1567930bd3cef149d9d9cc3aa8cb45aea73f8cce1a667897030a5cb81e",
        "220f31d4af22d7c746517b7666980beddb60eb5964f6c994963cfd3b107c0103",
        "c7a4e5e305c972656336f9bdd70dd99d662b4ee0ce6af49bcd2f533077bf5e4b",
        "3431fbe092f492dd61b815d09b5737a4787eec3e0b0c19b6d581e969d08d1578",
        "4529b0f623937b4240e173be7d49825e177cf7a42f03f358c040a95ebe82db2d",
    ],
    [
        "c6caa770ca41f03e3644784d484abc3511f9d6bd6439bae33fc2469d114331f9",
        "7359f7f6d4b8b8c47e68e1f3107e854fbfcd4a09bfad86e4331512fa06271d4b",
        "ee6cb7e020a1ff159ef281e243168cea4ad3fad36b6a3196eba2af5297d2788e",
        "4b46ab8a15af2d482db880d44170d3455194f40ec3aa8f63ffb1197f3016b97e",
        "811614ec466401e52288c352043cdb29277e39f723b3753f803753c6707371ad",
        "c6caa770ca41f03e3644784d484abc3511f9d6bd6439bae33fc2469d114331f9",
    ],
    [
        "50eb7993ce7a86b01cfc8ae8154245bf7c135675eb14f7e8f7a3f0abc374e75d",
        "72c886b4a6be276209408a3a02b46d3379330a34e631ea81b5a670e4f64898a2",
        "971c7a33752746fae2fbaedc04afcd255850c1969d8d40b10ee5c01ec2c294d2",
        "39d69a6d44967ecc832196052e6594f7f8594fb2919a34be4b0835b4771a45fa",
        "7f9c13b528d454fd0d2cb9a91d77d0d1d392b9cb31cb2bd609f27660d10198ae",
        "50eb7993ce7a86b01cfc8ae8154245bf7c135675eb14f7e8f7a3f0abc374e75d",
    ],
];

/// Preserves target assembly and local-label identities across the Memoir extraction.
#[test]
fn memoir_extraction_preserves_memory_assembly() {
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        for mode in 0..6 {
            let mut emitter = emit_memory_helpers(Target::parse(name).unwrap(), mode);
            let mut labels = emitter.take_internal_labels().into_iter().collect::<Vec<_>>();
            labels.sort();
            let hash = format!("{:x}", Sha256::digest(format!("{}\n{labels:?}", emitter.output())));
            let platform = match name { "linux-aarch64" => 1, "linux-x86_64" => 2, _ => 0 };
            actual.push(format!("{name} {mode} {hash}"));
            expected.push(format!("{name} {mode} {}", BASELINE[platform][mode]));
        }
    }
    assert_eq!(actual, expected, "allocator or collector assembly changed during extraction");
}

/// Emits the exact original allocator/collector inventory for fingerprints and target assembly.
fn emit_memory_helpers(target: Target, mode: usize) -> Emitter {
    let mut emitter = Emitter::new(target);
    emitter.pic_data_refs = mode == 1 || mode == 2;
    emitter.cdylib_boundary = mode == 2 || mode == 3;
    emitter.phpext_output = mode == 4;
    emitter.dead_strip = mode == 5;
    emit_heap_alloc(&mut emitter);
    emit_heap_grow_tail(&mut emitter);
    emit_heap_consolidate(&mut emitter);
    emit_heap_free(&mut emitter, true, true);
    emit_heap_debug_fail(&mut emitter);
    emit_heap_debug_check_live(&mut emitter);
    emit_heap_debug_validate_free_list(&mut emitter);
    emit_heap_debug_report(&mut emitter);
    emit_heap_kind(&mut emitter);
    incref::emit_incref(&mut emitter);
    decref_array::emit_decref_array(&mut emitter);
    decref_hash::emit_decref_hash(&mut emitter);
    decref_object::emit_decref_object(&mut emitter);
    emit_decref_mixed(&mut emitter);
    emit_decref_any(&mut emitter);
    emit_gc_collect_cycles(&mut emitter);
    emit_gc_mark_reachable(&mut emitter);
    emit_gc_note_child_ref(&mut emitter);
    emit_gc_destructors(&mut emitter);
    emit_gc_control(&mut emitter);
    emit_memory(&mut emitter);
    gc_candidates::emit(&mut emitter);
    emitter
}

/// Cross-assembles allocator and collector helpers for every target and mode.
#[test]
#[ignore = "requires clang with ELF and Apple AArch64 assembler support"]
fn memoir_core_assembles_on_all_supported_targets() {
    use std::{fs, path::PathBuf, process::Command, time::{SystemTime, UNIX_EPOCH}};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        /// Removes this test's unique sources and objects on every exit path.
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = Scratch(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
        .join(format!("memoir-core-targets-{}-{nonce}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    for (name, triple) in [
        ("macos-aarch64", "arm64-apple-macos11"), ("ios-arm64", "arm64-apple-ios13"),
        ("ios-sim-arm64", "arm64-apple-ios13-simulator"),
        ("linux-aarch64", "aarch64-linux-gnu"), ("linux-x86_64", "x86_64-linux-gnu"),
    ] {
        for mode in 0..6 {
            let emitter = emit_memory_helpers(Target::parse(name).unwrap(), mode);
            let syntax = if name == "linux-x86_64" { ".intel_syntax noprefix\n" } else { "" };
            let source = dir.0.join(format!("{name}-{mode}.s"));
            fs::write(&source, format!("{syntax}.text\n{}", emitter.output())).unwrap();
            let result = Command::new("clang").args(["-target", triple, "-c"]).arg(&source)
                .arg("-o").arg(source.with_extension("o")).output().unwrap();
            assert!(result.status.success(), "{name}, mode={mode}: {}",
                String::from_utf8_lossy(&result.stderr));
        }
    }
}
