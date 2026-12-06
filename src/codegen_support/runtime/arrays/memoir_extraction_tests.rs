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
        "455127f57e9f60cf987d174b8117619402e13e71df1c7fb886600099ea798027",
        "6b788a9615e59b50f9ba6cfee27a9617dec765cb57a520bfe1f0b3540ca8cc1f",
        "1218c34b17579d4ee124cdda49722fa54b019e5b45b171fdec53c0f0718032c1",
        "fababc2709d7c9eee6cb10c5ba5fe099b5df8e585435b5347d947fd35fcb873b",
        "5334ade2be8727cf80e82bf00eee18333d49951c6d4673d445e8976bc5b0e1ec",
        "2044dc8be6e0df508e45d9afe37ab2420b9a38b536ef129613861fc798a9841c",
    ],
    [
        "d6aa1c218c2a387f3a3d1c15e214335238efe6d4491962ed5de8aea3c11e8996",
        "17708ba2da06b1e9d8073db9a6fe23e85eb6417b8117a84915ac94c246ba4332",
        "8e96e4a6688bed25b8bbf0daadfc5bb73705c9127e6f3688af4842d38e5bc551",
        "b144de342f55e2606bb1dc45ae2e0c61c4d1444c59b5c11299cfb4a59f7b63e1",
        "c8e04b184b68c5482733abb3432adf767c9ba0bcd7b9a1e8f9244c326c187189",
        "d6aa1c218c2a387f3a3d1c15e214335238efe6d4491962ed5de8aea3c11e8996",
    ],
    [
        "6989391785d2f5ebf66ae20170e966da992bfc6bd2ccd26e2fe442a568a7c5d5",
        "3cd2af3c64929ae8164268b846ecf38416f523a8bdeff24138d4540121c592db",
        "01c604cf6c460c93e4d1867d0160e7545bb1082dcdc6df7f437e91b2069a439b",
        "d1863c1e1d838cca2bdc75f68ddf3da816d1919e079e219c57cb91d78589de66",
        "69b303c71e245659692afd02e8474477522e70242d61048df7fcabd93f820f31",
        "6989391785d2f5ebf66ae20170e966da992bfc6bd2ccd26e2fe442a568a7c5d5",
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
