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
        "74a07c04e1d0c105a93caeec3c74b1135cf3e20dcb95fb42637333b22ca2af8c",
        "df742eed117e185a2e153746328573ee6e806bd957b51adf7835d025f393ffd8",
        "b2883f93d8c9d49a34a9ad3680442d1576859cfd39742638fb44200d00f63f91",
        "522b339a4f9e693c149d59e5729b9c6dd9fbf6455ce2c6a869606c6af1da2f00",
        "704bd86734a1121af0c299bcef72e319e20ef30a80130da05f71c18b14a344ee",
        "1c525e8c4b0a499ee2b243d044dcb82a6d72268f6e99403e8955f5434e418b19",
    ],
    [
        "0cf8fa383c10c505c842c6896bd4aa1608a7efaf42c3be5de5de119cbbe54635",
        "4ef665ac6c951cae768e62b852a5be9a65c03e8dbd6a69b28745a17629f5ab21",
        "c6b5bc84a781ac38e32f17467c33eda17d9f919715c6286612d14f9e2c7a766b",
        "c6f9b19922231a9734e0439798987c45cf263086421d40fa1b6c02d76a6c5df6",
        "d3bce43942083d24f943d33f3b7bcff92aabcc4b36437fcf7e637ea8755c2a1a",
        "0cf8fa383c10c505c842c6896bd4aa1608a7efaf42c3be5de5de119cbbe54635",
    ],
    [
        "1beb27f17aa1df95781e7d9f250096dc6f623223b6bddc8f60a6606de332e544",
        "03a36ebf194822b031a38826c69280dc97f901bc2334246fae2d53a4b5a56f67",
        "5461cd41b66cbe4ef10485502d50bead8b6ba11b5075de398a1127c890275994",
        "9870293ee016d6942f49915d5b8e332d32453ebe29ca2d93fb1025a4584da973",
        "03ad12e8e932a7fc620b22f33d4164658cf44f6f8850a9d92d0d933b2565e742",
        "1beb27f17aa1df95781e7d9f250096dc6f623223b6bddc8f60a6606de332e544",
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
