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

// Captured before extraction from main 67760076f89c9d0eaaa0863b0fe25e3ce67d5b75.
const BASELINE: [[&str; 6]; 3] = [
    [
        "c962c046dd1fc489bc3bbb845229502cdf070c6ed5d130ff6c9b18ca4f5ef1ce",
        "cc410194e838e5c437afadc350958a99cc0ea7b73d852dd4b842bcde6aa6fd29",
        "80df18e471c183f68e43964c57616852a718f43d7e77e99951042ec2b71d4540",
        "a49ddc699194a37ff901f7ac6db56943c63603d2a99961a039559e1215e0b094",
        "9ea3a835f2111385d138f15779f041175645cb46f302c5157d4e25d2ec3fe534",
        "e44b39f24e505f6effdb33c806a6f6d4ef96109e6e6e1fdc921983027c88e0bc",
    ],
    [
        "e2522687a164d2dd57f062b6e0aef9367da0b134d28fa81198ad96bf37db349b",
        "eaed585d8cb88d9458b6e6b67ac743406008183e79751eb80e747cac32e54a7b",
        "ca137e2dd7896dafa73309d3dd89b01c7b1e1558b5e9fccd8898f7fea9b85cbe",
        "2d0e0df76a2a80b5af84fc302a3a3d454731475fe6a71bd7f51263b286136da0",
        "e6398a0c1163f8c7e9a9884ce2106e52b9594bd12811b321623a3433ca989d2e",
        "e2522687a164d2dd57f062b6e0aef9367da0b134d28fa81198ad96bf37db349b",
    ],
    [
        "d9af2451000698d9064195a6a67334a6368339926abce1ba5e18f6fc5e132b4a",
        "be6ab0b9d26cb1a775275b1c28a59c73a2601543cb321812ae3c895b79553046",
        "1a6725ec7c665574dcbd62d662af4dcfa280c6d74f3406bcb401c04f5459944f",
        "1419204b0b6f081496efc735251b69b7fe1ab7eb51d729eaa8e850c47c3cbdc8",
        "d20036cdffe7c1c075cc52fb44eb1ecc73cf3112b979e491d591ea509bcb6f2e",
        "d9af2451000698d9064195a6a67334a6368339926abce1ba5e18f6fc5e132b4a",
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
