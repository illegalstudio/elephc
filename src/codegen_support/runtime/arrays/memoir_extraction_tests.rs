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
        "06a29845d43d322ed367ccd54c6456888ee981ca81f01591d2caeb91241efb69",
        "2f22feb8e96c315c98dc32d8226cf4481dca0869ad563abe87283a26ef292b1b",
        "3383cbac8e181485222ce9a052b49baf909059d29fce04c5703cc249955449be",
        "478f0fa742bd0b1b161528f738d78fbb1977accf65690c58f795d17c5a25e189",
        "05001146f3138a8a6d6c3bad17849e3da1951bf33c678b8e4706d1a8f699b6bf",
        "42f42198fb141ffd1efa0509a7a6372052fd2cf1b399de07252089d97ba5f911",
    ],
    [
        "6e168153a7786d36d7bf4fb9cc52d2d19f2e4bb4d36aed10e1bb66eeab95126c",
        "6e56ee5cd10fe7f0157d82c29deb9772c83ed8dc0b919ca8724a5fbb420b2532",
        "24a4809908a56a5028746bebebbb840daf0fd042a27823919ac60ecd3469f10d",
        "a95bfab6cbdf414b7d3e94fc88fb802fafe39f472c7d87325a2634734acd6cd5",
        "b07bfd5b3b01034a07ce8b98257c544a39b512cfbbecdf45206d4a14c945ab30",
        "6e168153a7786d36d7bf4fb9cc52d2d19f2e4bb4d36aed10e1bb66eeab95126c",
    ],
    [
        "4a86488b33f15511b3d70809c6569cc5ea5b929453feeacaa5c59bab9535de9a",
        "58c03ed30517c4dacdeb33d4c8ea9a41226c3bc98e68f6e9fabbf08d86a33442",
        "87d2dd098992085d3a267a5ad114e4ba6326c8e5cf6eee5f49c788d08f8e269a",
        "da90d787b5d5d5832c76001d31506d597d5ef7e3c748eaf80b442a2b6b482437",
        "90e110a9583f570a8bdd0b9498c60d0fad5f7fd3cd8c969816c58413815a3129",
        "4a86488b33f15511b3d70809c6569cc5ea5b929453feeacaa5c59bab9535de9a",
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
