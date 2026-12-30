//! Purpose:
//! Pins value-storage helpers and runtime data before their Memoir extraction.
//!
//! Called from:
//! - Focused compiler unit tests for memory modularization.
//!
//! Key details:
//! - Main 15c1b7776d adds reviewed syslog and Directory fixed data to the fingerprint.
//! - Includes the APM fixed-data slots from main 8fd1043dbe.
//! - The current baseline includes reviewed value-ownership fixes rebased through main 3faa35c4d9.
//! - Childless mixed cells are released directly without a deep cleanup frame.
//! - Empty child-owning object properties bypass guarded release after descriptor dispatch.
//! - All supported targets cover independent emission flags and optional memory features.
//! - Fixed memory data and dead-strip label bookkeeping participate in each fingerprint.

use super::{arrays, buffers, data, reference_cells, strings};
use crate::codegen_support::{emit::Emitter, platform::Target, RuntimeFeatures};
use crate::php_version::PhpVersion;
use sha2::{Digest, Sha256};

/// Zero child payloads skip guarded release after descriptor dispatch, without taxing scalar slots.
#[test]
fn memoir_object_empty_properties_skip_guarded_dispatch_on_all_targets() {
    use crate::codegen_support::platform::Arch;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        for pic in [false, true] {
            for expanded in [false, true] {
                let target = Target::parse(name).unwrap();
                let mut emitter = Emitter::new(target);
                emitter.pic_data_refs = pic;
                arrays::emit_object_free_deep(&mut emitter, RuntimeFeatures {
                    native_reference_validation: expanded, ..RuntimeFeatures::none()
                });
                let asm = emitter.output();
                let body = asm.split_once("__rt_object_free_deep_loop:").unwrap().1
                    .split_once("__rt_object_free_deep_release_runtime:").unwrap().0;
                let (load, empty, descriptor) = if target.arch == Arch::AArch64 {
                    ("ldr x14, [x9, x10]", "cbz x14, __rt_object_free_deep_next", "ldrb w15, [x11, x12]")
                } else {
                    ("mov rax, QWORD PTR [r11 + rcx]", "jz __rt_object_free_deep_next", "movzx r8, BYTE PTR [r11 + r10]")
                };
                assert!(body.find(load).unwrap() < body.find(descriptor).unwrap(), "{name}, pic={pic}");
                assert!(!body.contains(empty), "{name}: scalar slots need no extra null check");
                let release = asm.split_once("__rt_object_free_deep_release_runtime:").unwrap().1;
                assert!(release.find(empty).unwrap() < release.find("__rt_cleanup_invoke").unwrap(),
                    "{name}: only empty children bypass throwing child protection");
                assert!(release.contains("__rt_callable_descriptor_release"), "{name}: retain callable retirement");
            }
        }
    }
}

/// Preserves memory-value assembly, ABI modes, optional hooks and all fixed runtime data.
#[test]
fn memoir_values_and_memory_data_preserve_assembly() {
    let mut actual = Vec::new();
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        for mode in 0..6 {
            for expanded in [false, true] {
                let heap = if expanded { 134_217_728 } else { 262_144 };
                let target = Target::parse(name).unwrap();
                let mut emitter = emit_value_helpers(target, mode, expanded, heap);
                let mut labels = emitter.take_internal_labels().into_iter().collect::<Vec<_>>();
                labels.sort();
                let fixed = data::emit_fixed_data_for_memory_fingerprint(
                    heap,
                    target,
                    PhpVersion::default(),
                    crate::codegen_support::RuntimeFeatures::none(),
                );
                let value = format!("{}\n{labels:?}\n{fixed}", emitter.output());
                let hash = format!("{:x}", Sha256::digest(value));
                actual.push(format!("{name} {mode} {expanded} {hash}"));
            }
        }
    }
    assert_eq!(actual.join("\n"), include_str!("memoir_values_baseline.txt").trim(),
        "value helpers or fixed runtime data changed against the reviewed baseline");
}

/// Plain integers bypass heap dispatch while strings, containers and managed cells retain it.
#[test]
fn memoir_hash_integer_retirement_bypasses_heap_dispatch_on_all_targets() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        arrays::emit_hash_free_deep(&mut emitter);
        let asm = emitter.output();
        let arm = target.arch == crate::codegen_support::platform::Arch::AArch64;
        let entry = if arm { "__rt_hash_free_deep_after_key:" } else { "__rt_hash_free_deep_value:" };
        let dispatch = asm.split_once(entry).unwrap().1;
        let integer = if arm { "cmp x14, #0" } else { "cmp r8, 0" };
        let skip = if arm { "b.eq __rt_hash_free_deep_next" } else { "je __rt_hash_free_deep_next" };
        let string = if arm { "cmp x14, #1" } else { "cmp r8, 1" };
        assert!(dispatch.find(integer).unwrap() < dispatch.find(skip).unwrap(), "{name}");
        assert!(dispatch.find(skip).unwrap() < dispatch.find(string).unwrap(), "{name}");
        for tag in [4, 5, 6, 7, 10, 11] {
            let comparison = if arm { format!("cmp x14, #{tag}") } else { format!("cmp r8, {tag}") };
            assert!(dispatch.contains(&comparison), "{name}: retain heap tag {tag} dispatch");
        }
    }
}

/// Full batches clear eight markers and leave capacities below eight to the original tail.
#[test]
fn memoir_hash_new_bulk_has_a_bounded_remainder_on_all_targets() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        arrays::emit_hash_new(&mut emitter);
        let asm = emitter.output();
        let arm = target.arch == crate::codegen_support::platform::Arch::AArch64;
        let (before, bulk) = asm.split_once("__rt_hash_new_bulk:\n").unwrap();
        assert!(before.contains(if arm { "cmp x9, #8" } else { "cmp r11, 8" }), "{name}");
        assert!(before.contains(if arm { "b.lo __rt_hash_new_zero" } else { "jb __rt_hash_new_zero" }), "{name}");
        let (batch, tail) = bulk.split_once("__rt_hash_new_zero:\n").unwrap();
        for index in 0..8 {
            let store = if arm { format!("str xzr, [x11, #{}]", index * 64) }
                else { format!("mov QWORD PTR [r10 + {}], 0", index * 64) };
            assert!(batch.contains(&store), "{name}: marker {index}");
        }
        assert!(batch.contains(if arm { "sub x9, x9, #8" } else { "sub r11, 8" }), "{name}");
        assert!(batch.contains(if arm { "b.hs __rt_hash_new_bulk" } else { "jae __rt_hash_new_bulk" }), "{name}");
        assert!(tail.contains(if arm { "sub x9, x9, #1" } else { "sub r11, 1" }), "{name}");
    }
}

/// The native constructor clears exactly the requested markers, including short and partial batches.
#[test]
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn memoir_hash_new_bulk_preserves_capacity_guards_and_payload_bytes() {
    use std::{fs, path::PathBuf, process::Command, time::{SystemTime, UNIX_EPOCH}};
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        /// Removes this test's native sources, object files and executable on every exit path.
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let scratch = Scratch(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
        .join(format!("memoir-hash-capacity-{}-{nonce}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let arm = cfg!(target_arch = "aarch64");
    let target = Target::parse(if arm { "linux-aarch64" } else { "linux-x86_64" }).unwrap();
    let mut emitter = Emitter::new(target);
    arrays::emit_hash_new(&mut emitter);
    let syntax = if arm { "" } else { ".intel_syntax noprefix\n" };
    let allocator = if arm { "b test_allocate\n" }
        else { "push rbp\nmov rbp, rsp\nmov rdi, rax\ncall test_allocate\npop rbp\nret\n" };
    let assembly = scratch.0.join("constructor.s");
    fs::write(&assembly, format!("{syntax}.text\n{}\n.globl __rt_heap_alloc\n__rt_heap_alloc:\n{allocator}\n.data\n_arr_cap_err_msg:\n.zero 256\n.section .note.GNU-stack,\"\",@progbits\n", emitter.output())).unwrap();
    let source = scratch.0.join("capacity.c");
    fs::write(&source, r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static unsigned char *blocks[2], *payloads[2];
static size_t sizes[2], allocations;
extern uint64_t *__rt_hash_new(int64_t capacity, uint64_t type);
/* Poison every byte so a skipped marker or an excessive store remains observable. */
void *test_allocate(size_t size) {
    if (allocations >= 2) abort();
    unsigned char *block = malloc(size + 32);
    if (!block) abort();
    memset(block, 0xa5, size + 32);
    blocks[allocations] = block;
    sizes[allocations] = size;
    payloads[allocations] = block + 16;
    return payloads[allocations++];
}
#define CHECK(condition) do { if (!(condition)) { fprintf(stderr, "%s at line %d\n", #condition, __LINE__); return 1; } } while (0)
/* Check every remainder and both sides of successive complete-batch boundaries. */
int main(void) {
    const int64_t capacities[] = {INT64_MIN, -100, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33, 63, 64, 65, 129};
    for (size_t sample = 0; sample < sizeof(capacities) / sizeof(capacities[0]); sample++) {
        allocations = 0;
        size_t count = capacities[sample] > 0 ? (size_t)capacities[sample] : 0;
        uint64_t *header = __rt_hash_new(capacities[sample], 7);
        CHECK(allocations == 2 && sizes[0] == count * 64 && sizes[1] == 64);
        CHECK(header == (uint64_t *)payloads[1]);
        CHECK(header[0] == 0 && header[1] == count && header[2] == 7);
        CHECK(header[3] == UINT64_MAX && header[4] == UINT64_MAX);
        CHECK(header[5] == (uintptr_t)payloads[0] && header[6] == 0);
        CHECK(header[7] == (UINT64_C(1) << 63));
        for (size_t entry = 0; entry < count; entry++) {
            CHECK(*(uint64_t *)(payloads[0] + entry * 64) == 0);
            for (size_t byte = 8; byte < 64; byte++) CHECK(payloads[0][entry * 64 + byte] == 0xa5);
        }
        for (size_t byte = 0; byte < 16; byte++) {
            CHECK(blocks[0][byte] == 0xa5);
            CHECK(payloads[0][count * 64 + byte] == 0xa5);
            CHECK(payloads[1][64 + byte] == 0xa5);
        }
        free(blocks[0]);
        free(blocks[1]);
    }
    puts("ok");
    return 0;
}
"#).unwrap();
    let binary = scratch.0.join("capacity");
    let build = Command::new("cc").args(["-O1", "-std=c11"]).arg(&source).arg(&assembly)
        .arg("-o").arg(&binary).output().unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let result = Command::new(&binary).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert_eq!(String::from_utf8_lossy(&result.stdout), "ok\n");
}

/// Emits the complete moved value-helper inventory through the real compiler adapter.
fn emit_value_helpers(target: Target, mode: u8, expanded: bool, heap: usize) -> Emitter {
    let mut emitter = Emitter::new(target);
    emitter.pic_data_refs = mode == 1 || mode == 2;
    emitter.cdylib_boundary = mode == 2 || mode == 3;
    emitter.phpext_output = mode == 4;
    emitter.dead_strip = mode == 5;
    emitter.concat_capacity = strings::concat_scratch::scratch_capacity(heap);
    let features = RuntimeFeatures {
        eval_bridge: expanded, fiber: expanded, generator: expanded,
        native_reference_validation: expanded, directory_resource: expanded,
        popen_resource: expanded, ..RuntimeFeatures::none()
    };
    arrays::emit_array_new(&mut emitter);
    arrays::emit_array_grow(&mut emitter);
    arrays::emit_hash_new(&mut emitter);
    arrays::emit_hash_grow(&mut emitter);
    arrays::emit_hash_pin(&mut emitter);
    arrays::emit_mixed_reuse_int_cell(&mut emitter);
    arrays::emit_array_free_deep(&mut emitter);
    arrays::emit_hash_free_deep(&mut emitter);
    arrays::emit_object_free_deep(&mut emitter, features);
    arrays::emit_mixed_free_deep(&mut emitter, features);
    arrays::emit_array_ensure_unique(&mut emitter);
    arrays::emit_hash_ensure_unique(&mut emitter);
    arrays::emit_array_clone_shallow(&mut emitter);
    arrays::emit_hash_clone_shallow(&mut emitter);
    arrays::emit_mixed_clone(&mut emitter);
    strings::emit_str_persist(&mut emitter, expanded);
    strings::emit_str_new_owned(&mut emitter);
    strings::emit_concat_scratch(&mut emitter);
    buffers::emit_buffer_new(&mut emitter);
    buffers::emit_buffer_free(&mut emitter);
    buffers::emit_buffer_len(&mut emitter);
    buffers::emit_buffer_resolve(&mut emitter);
    buffers::emit_buffer_try_resolve(&mut emitter);
    buffers::emit_buffer_bounds_fail(&mut emitter);
    buffers::emit_buffer_registry_fail(&mut emitter);
    buffers::emit_buffer_use_after_free(&mut emitter);
    reference_cells::emit_reference_cells(&mut emitter, expanded);
    emitter
}

/// Assembles moved helpers and complete fixed data for every supported target and mode.
#[test]
#[ignore = "requires clang with ELF and Apple AArch64 assembler support"]
fn memoir_value_helpers_assemble_on_all_supported_targets() {
    use std::{fs, path::PathBuf, process::Command, time::{SystemTime, UNIX_EPOCH}};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        /// Removes this test's sources and objects on success or failure.
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = Scratch(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
        .join(format!("memoir-value-targets-{}-{nonce}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    for (name, triple) in [
        ("macos-aarch64", "arm64-apple-macos11"), ("ios-arm64", "arm64-apple-ios13"),
        ("ios-sim-arm64", "arm64-apple-ios13-simulator"),
        ("linux-aarch64", "aarch64-linux-gnu"), ("linux-x86_64", "x86_64-linux-gnu"),
    ] {
        for mode in 0..6 {
            for expanded in [false, true] {
                let target = Target::parse(name).unwrap();
                let emitter = emit_value_helpers(target, mode, expanded, 262_144);
                let prefix = if name == "linux-x86_64" { ".intel_syntax noprefix\n" } else { "" };
                let fixed = data::emit_runtime_data_fixed(
                    262_144,
                    target,
                    PhpVersion::default(),
                    crate::codegen_support::RuntimeFeatures::none(),
                );
                let source = dir.0.join(format!("{name}-{mode}-{expanded}.s"));
                fs::write(&source, format!("{prefix}.text\n{}\n.data\n{fixed}", emitter.output())).unwrap();
                let result = Command::new("clang").args(["-target", triple, "-c"]).arg(&source)
                    .arg("-o").arg(source.with_extension("o")).output().unwrap();
                assert!(result.status.success(), "{name}, mode={mode}, expanded={expanded}: {}",
                    String::from_utf8_lossy(&result.stderr));
            }
        }
    }
}
