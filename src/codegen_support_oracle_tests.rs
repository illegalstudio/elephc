#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]
//! Oracle tests for the extracted `elephc-codegen-support::{linker, bundles,
//! link_plan, link_planning}` modules: they run in the root crate so the
//! root-installed hooks and the repository layout (CI workflows, fixtures) are available.

mod linker__linker__in_tree {
use crate::linker::in_tree::{AsmMode, applies_to, counters, assemble_with};
use crate::linker::bridges::ffi_archive_has_fixture_symbol;

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// Serializes the tests that read the process-wide counters and environment.
    static LOCK: Mutex<()> = Mutex::new(());

    /// The macOS arm64 target the in-tree assembler applies to.
    fn mac_arm() -> Target {
        Target::new(Platform::MacOS, Arch::AArch64)
    }

    /// A scratch directory unique to one test.
    #[allow(dead_code)]
    fn scratch(name: &str) -> PathBuf {
        crate::linker::archive_dedup::create_private_dir(&format!("elephc_in_tree_{name}_"))
            .expect("scratch dir")
    }

    /// `ELEPHC_TEST_ASM` values map onto modes; anything unknown is `Auto`.
    #[test]
    fn harness_switch_values_map_onto_modes() {
        assert_eq!(AsmMode::parse(None), AsmMode::Auto);
        assert_eq!(AsmMode::parse(Some("system")), AsmMode::System);
        assert_eq!(AsmMode::parse(Some("both")), AsmMode::Verify);
        assert_eq!(AsmMode::parse(Some("nonsense")), AsmMode::Auto);
    }

    /// The in-tree assembler applies to macOS arm64 and to no other target.
    #[test]
    fn only_macos_aarch64_is_in_tree() {
        assert!(applies_to(mac_arm()));
        assert!(!applies_to(Target::new(Platform::Linux, Arch::AArch64)));
        assert!(!applies_to(Target::new(Platform::Linux, Arch::X86_64)));
        assert!(!applies_to(Target::new(Platform::MacOS, Arch::X86_64)));
    }

    /// A target the in-tree assembler does not cover goes straight to the system closure and
    /// never touches the counters.
    #[test]
    fn other_targets_use_only_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let before = counters();
        let called = std::cell::Cell::new(0);
        let system = |_: &Path| {
            called.set(called.get() + 1);
            Ok(())
        };
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let outcome =
            assemble_with(target, "nop\n", Path::new("/nonexistent"), AsmMode::Auto, "t", &system)
                .unwrap();
        assert!(!outcome.in_tree);
        assert_eq!(called.get(), 1);
        assert_eq!(counters(), before);
    }

    /// A directive the in-tree assembler does not model (`.cfi_startproc`, in a balanced frame
    /// that `as` accepts silently) is refused, counted as a fallback and handed to the system
    /// closure, whose non-empty object is the one left behind.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn an_unsupported_directive_falls_back_to_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("fallback");
        let object = dir.join("out.o");
        let listing =
            ".globl _main\n.p2align 2\n_main:\n.cfi_startproc\n    ret\n.cfi_endproc\n";
        let before = counters();
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Auto)
            .unwrap_or_else(|error| panic!("{error}"));
        let after = counters();
        assert!(!outcome.in_tree);
        let reason = outcome.fallback_reason.expect("the refusal is reported");
        assert_eq!(reason, "directive: .cfi_startproc");
        assert_eq!(after.in_tree, before.in_tree);
        assert_eq!(after.fallbacks, before.fallbacks + 1);
        let size = std::fs::metadata(&object).expect("the system assembler wrote the object").len();
        assert!(size > 0, "the object is empty");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A listing with a directive the in-tree assembler refuses (`.subsections_via_symbols`)
    /// falls back to `as`, and the object that results still links and runs.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_fallback_listing_still_links_and_runs() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("fallback_run");
        let object = dir.join("out.o");
        let listing = ".globl _main\n.p2align 2\n_main:\n    mov x0, #7\n    ret\n.subsections_via_symbols\n";
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Auto)
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(!outcome.in_tree);
        let reason = outcome.fallback_reason.expect("the refusal is reported");
        assert!(reason.contains("subsections_via_symbols"), "{reason}");
        let exe = dir.join("prog");
        let link = std::process::Command::new("cc").arg(&object).arg("-o").arg(&exe).output().unwrap();
        assert!(link.status.success(), "{}", String::from_utf8_lossy(&link.stderr));
        let run = std::process::Command::new(&exe).status().unwrap();
        assert_eq!(run.code(), Some(7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A supported listing is assembled in process, counted, and verified byte-for-byte against
    /// the system assembler in `Verify` mode.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn verify_mode_accepts_a_supported_listing_and_counts_it() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("verify");
        let object = dir.join("out.o");
        let listing = ".globl _main\n.p2align 2\n_main:\n    mov x0, #7\n    bl _other\n    ret\n";
        let before = counters();
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Verify).unwrap();
        assert!(outcome.in_tree);
        assert_eq!(counters().in_tree, before.in_tree + 1);
        assert!(!sibling(&object, "system").exists(), "a verified pair leaves no reference file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The forms main's emitter writes that the branch's did not: trailing `;` and `//`
    /// comments on instructions and labels, `.comm` symbols (undefined externals carrying their
    /// size in the object, as `as` writes them), forward references to local labels, and several
    /// undefined and exported symbols whose table order `as` decides.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn comments_commons_and_symbol_order_match_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("forms");
        let object = dir.join("out.o");
        let listing = "\
.text
.globl _main
.p2align 2
_main:
    bl _helper                     ; forward reference to a local symbol
    adrp x0, _counter@PAGE         // a common symbol
    add x0, x0, _counter@PAGEOFF
    bl _undefined_b
    bl _undefined_a
    ret
_helper: ; a label with a comment
    ret
.globl _zed
_zed:
    ret
.globl _alpha
_alpha:
    ret
.data
.p2align 3
_table:
    .quad _helper
    .quad _undefined_a
.comm _counter, 8, 3
";
        let before = counters();
        let outcome = assemble_text(mac_arm(), listing, &object, AsmMode::Verify)
            .unwrap_or_else(|error| panic!("{error}"));
        let after = counters();
        assert!(outcome.in_tree, "fell back: {:?}", outcome.fallback_reason);
        assert!(
            after.verified_exact + after.verified_normalized
                > before.verified_exact + before.verified_normalized
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A label and a directive on one line, with a comment marker inside the string, is never
    /// assembled into a different object: in `Verify` mode the call either yields an object equal
    /// to `as`'s or falls back to `as`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_label_and_string_directive_on_one_line_never_differs_from_the_system_assembler() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("label_string");
        for (name, line) in [
            ("semi", "Lstr: .ascii \"a;b\""),
            ("slashes", "Lstr: .ascii \"a//b\""),
            ("comment", "Lstr: .ascii \"ab\" ; note"),
        ] {
            let object = dir.join(format!("{name}.o"));
            let listing = format!(".globl _main\n.p2align 2\n_main:\n    ret\n.data\n{line}\n");
            let outcome = assemble_text(mac_arm(), &listing, &object, AsmMode::Verify)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(
                outcome.in_tree || outcome.fallback_reason.is_some(),
                "{name}: neither verified nor refused"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Verify mode reports a difference loudly: with a reference closure that writes other
    /// bytes, the call fails, names both objects and keeps them for inspection.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn verify_mode_fails_loudly_on_a_difference() {
        let _guard = LOCK.lock().unwrap();
        let dir = scratch("mismatch");
        let object = dir.join("out.o");
        let listing = ".globl _main\n.p2align 2\n_main:\n    ret\n";
        let liar = |out: &Path| std::fs::write(out, b"not the same").map_err(|e| e.to_string());
        let error = assemble_with(mac_arm(), listing, &object, AsmMode::Verify, "liar", &liar)
            .expect_err("a differing reference must fail");
        assert!(error.contains("ELEPHC_ASM_VERIFY"), "{error}");
        assert!(sibling(&object, "intree").exists());
        assert!(sibling(&object, "system").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

}

mod linker__linker__object_compare {
use crate::linker::object_compare::{compare, canonicalize, Comparison};
use crate::bundles::manifest::Manifest;

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// Builds a minimal arm64 Mach-O relocatable object (header, an empty segment, `LC_SYMTAB`
    /// and `LC_DYSYMTAB`) around `symbols` (name, `n_type`, `n_sect`) and the `LC_DYSYMTAB`
    /// `fields`, so the partition checks run on any host without `as`.
    fn synthetic_object(symbols: &[(&str, u8, u8)], fields: [u32; 18]) -> Vec<u8> {
        let mut strtab = vec![0u8];
        let mut entries = Vec::new();
        for (name, n_type, n_sect) in symbols {
            entries.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
            entries.extend_from_slice(&[*n_type, *n_sect, 0, 0]);
            entries.extend_from_slice(&0u64.to_le_bytes());
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let commands_size = 72 + 24 + 80;
        let symoff = 32 + commands_size;
        let stroff = symoff + entries.len();
        let mut object = Vec::new();
        for word in [0xfeed_facfu32, 0x0100_000c, 0, 1, 3, commands_size as u32, 0, 0] {
            object.extend_from_slice(&word.to_le_bytes());
        }
        object.extend_from_slice(&0x19u32.to_le_bytes());
        object.extend_from_slice(&72u32.to_le_bytes());
        object.extend_from_slice(&[0u8; 64]);
        object.extend_from_slice(&2u32.to_le_bytes());
        object.extend_from_slice(&24u32.to_le_bytes());
        for word in [symoff as u32, symbols.len() as u32, stroff as u32, strtab.len() as u32] {
            object.extend_from_slice(&word.to_le_bytes());
        }
        object.extend_from_slice(&0xbu32.to_le_bytes());
        object.extend_from_slice(&80u32.to_le_bytes());
        for field in fields {
            object.extend_from_slice(&field.to_le_bytes());
        }
        object.extend_from_slice(&entries);
        object.extend_from_slice(&strtab);
        object
    }

    /// `LC_DYSYMTAB` fields for the three ranges, with every table empty.
    fn partition(local: [u32; 2], extdef: [u32; 2], undef: [u32; 2]) -> [u32; 18] {
        let mut fields = [0u32; 18];
        fields[..6].copy_from_slice(&[local[0], local[1], extdef[0], extdef[1], undef[0], undef[1]]);
        fields
    }

    /// A local, two exported symbols and an undefined one, correctly partitioned.
    const SYMBOLS: [(&str, u8, u8); 4] = [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x01, 0)];

    /// The partition matching [`SYMBOLS`].
    fn good() -> [u32; 18] {
        partition([0, 1], [1, 2], [3, 1])
    }

    /// Asserts that comparing the two objects is `Different` and the message contains `needle`.
    fn assert_different(first: &[u8], second: &[u8], needle: &str) {
        match compare(first, second) {
            Comparison::Different(message) => {
                assert!(message.contains(needle), "expected `{needle}` in `{message}`")
            }
            other => panic!("expected a difference mentioning `{needle}`, got {other:?}"),
        }
    }

    /// A correct partition compares equal to itself, and the synthetic builder is parseable.
    #[test]
    fn a_valid_partition_is_accepted() {
        let object = synthetic_object(&SYMBOLS, good());
        assert!(canonicalize(&object).is_some());
        assert_eq!(compare(&object, &object.clone()), Comparison::Identical);
        let again = synthetic_object(&SYMBOLS, good());
        assert_eq!(compare(&object, &again), Comparison::Identical);
    }

    /// An exported symbol counted in the local range makes its object `Different`.
    #[test]
    fn an_exported_symbol_counted_as_local_is_different() {
        let valid = synthetic_object(&SYMBOLS, good());
        let wrong = synthetic_object(&SYMBOLS, partition([0, 2], [2, 1], [3, 1]));
        assert_different(&valid, &wrong, "second object: LC_DYSYMTAB local range [0, +2)");
        assert_different(&wrong, &valid, "first object: LC_DYSYMTAB local range [0, +2)");
    }

    /// An undefined range starting one symbol late is not contiguous and is `Different`.
    #[test]
    fn iundefsym_off_by_one_is_different() {
        let valid = synthetic_object(&SYMBOLS, good());
        let wrong = synthetic_object(&SYMBOLS, partition([0, 1], [1, 2], [4, 1]));
        assert_different(&valid, &wrong, "not contiguous");
    }

    /// Ranges that disagree between the objects, each internally valid, are `Different`.
    #[test]
    fn nextdefsym_differing_between_the_objects_is_different() {
        let symbols: [(&str, u8, u8); 4] = [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x01, 0), ("_u", 0x01, 0)];
        let one = synthetic_object(&SYMBOLS, good());
        let other = synthetic_object(&symbols, partition([0, 1], [1, 1], [2, 2]));
        assert_different(&one, &other, "symbol _b differs");
    }

    /// With equal symbol sets, a `LC_DYSYMTAB`-only difference (a table offset with a zero count)
    /// is still reported by its field name.
    #[test]
    fn a_dysymtab_only_difference_is_named_by_field() {
        let one = synthetic_object(&SYMBOLS, good());
        let mut fields = good();
        fields[6] = 0x400;
        let other = synthetic_object(&SYMBOLS, fields);
        assert_different(&one, &other, "LC_DYSYMTAB tocoff differs");
    }

    /// A non-empty indirect symbol table on one side is refused.
    #[test]
    fn a_non_empty_indirect_symbol_table_is_different() {
        let valid = synthetic_object(&SYMBOLS, good());
        let mut fields = good();
        fields[12] = 0x400;
        fields[13] = 2;
        let wrong = synthetic_object(&SYMBOLS, fields);
        assert_different(&valid, &wrong, "indirectsym");
    }

    /// The local range may differ by exactly the `ltmp`/`L` locals the normalization drops, and
    /// by nothing else: one extra `ltmp` local is equivalent, one extra ordinary local is not.
    #[test]
    fn the_local_count_may_differ_only_by_the_dropped_locals() {
        let plain = synthetic_object(&SYMBOLS, good());
        let with_ltmp: [(&str, u8, u8); 5] =
            [("ltmp0", 0x0e, 1), ("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x01, 0)];
        let shifted = synthetic_object(&with_ltmp, partition([0, 2], [2, 2], [4, 1]));
        assert_eq!(compare(&plain, &shifted), Comparison::Equivalent);
        let with_local: [(&str, u8, u8); 5] =
            [("_m", 0x0e, 1), ("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x01, 0)];
        let extra = synthetic_object(&with_local, partition([0, 2], [2, 2], [4, 1]));
        assert_different(&plain, &extra, "symbol _m only in the second object");
    }

    /// A kind mismatch inside a correctly sized range is caught: an undefined external in the
    /// exported range, and a defined symbol in the undefined range.
    #[test]
    fn a_symbol_of_the_wrong_kind_in_a_range_is_different() {
        let swapped: [(&str, u8, u8); 4] = [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x01, 0), ("_u", 0x0f, 1)];
        let wrong = synthetic_object(&swapped, good());
        let valid = synthetic_object(&SYMBOLS, good());
        assert_different(&valid, &wrong, "exported defined range [1, +2) holds symbol 2");
        let undefined_defined: [(&str, u8, u8); 4] =
            [("_l", 0x0e, 1), ("_a", 0x0f, 1), ("_b", 0x0f, 1), ("_u", 0x0f, 1)];
        let wrong = synthetic_object(&undefined_defined, good());
        assert_different(&valid, &wrong, "undefined range [3, +1) holds symbol 3");
    }

    /// A real pair, the in-tree writer's object against `as`'s for one listing with locals, a
    /// private-extern, exported and undefined symbols and a `.comm`, passes the partition checks
    /// on both sides and compares as not `Different`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_real_in_tree_and_system_pair_passes_the_partition_checks() {
        let listing = ".text\n.globl _main\n.p2align 2\n_main:\n    bl _helper\n    adrp x0, _counter@PAGE\n    \
add x0, x0, _counter@PAGEOFF\n    bl _undefined_b\n    bl _undefined_a\n    ret\n_helper:\n    ret\n.globl _zed\n_zed:\n    ret\n\
.private_extern _priv\n_priv:\n    ret\n.globl _alpha\n_alpha:\n    ret\nLloc:\n    ret\n.data\n.p2align 3\n_table:\n    \
.quad _helper\n    .quad _undefined_a\n    .quad Lloc\n.comm _counter, 8, 3\n";
        let system = system_object(listing, "pair_system").unwrap();
        let ours = crate::linker::inhouse::assemble(listing).expect("the in-tree assembler handles the listing");
        for (name, object) in [("system", &system), ("in-tree", &ours)] {
            let canonical = canonicalize(object).unwrap_or_else(|| panic!("{name} object parses"));
            assert_eq!(canonical.partition_error, None, "{name} partition");
            assert!(canonical.dysymtab.is_some(), "{name} has an LC_DYSYMTAB");
        }
        assert!(
            matches!(compare(&system, &ours), Comparison::Identical | Comparison::Equivalent),
            "{:?}",
            compare(&system, &ours)
        );
    }

    /// Identical bytes are `Identical`, and garbage never compares `Equivalent`.
    #[test]
    fn identical_and_unparsable_inputs() {
        assert_eq!(compare(b"abc", b"abc"), Comparison::Identical);
        assert!(matches!(compare(b"abc", b"abd"), Comparison::Different(_)));
    }

    /// Assembles `listing` with the system assembler and returns its object, or `None` when
    /// `as` is unavailable or refuses it.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn system_object(listing: &str, name: &str) -> Option<Vec<u8>> {
        let dir = crate::linker::archive_dedup::create_private_dir(&format!("elephc_cmp_{name}_"))?;
        let (source, object) = (dir.join("a.s"), dir.join("a.o"));
        std::fs::write(&source, listing).ok()?;
        let status = std::process::Command::new("as")
            .args(["-arch", "arm64", "-o"])
            .arg(&object)
            .arg(&source)
            .status()
            .ok()?;
        let bytes = status.success().then(|| std::fs::read(&object).ok()).flatten();
        let _ = std::fs::remove_dir_all(&dir);
        bytes
    }

    /// Two listings that differ in one instruction are `Different`, not `Equivalent`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_changed_instruction_is_a_difference() {
        let one = system_object(".globl _f\n_f:\n    mov x0, #1\n    ret\n", "one").unwrap();
        let two = system_object(".globl _f\n_f:\n    mov x0, #2\n    ret\n", "two").unwrap();
        assert!(matches!(compare(&one, &two), Comparison::Different(_)));
    }

    /// The same listing assembled twice is identical and parses.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn the_same_listing_twice_is_identical() {
        let listing = ".globl _a\n.globl _b\n_a:\n    ret\n_b:\n    bl _external\n    ret\n";
        let one = system_object(listing, "ord1").unwrap();
        let again = system_object(listing, "ord2").unwrap();
        assert_eq!(compare(&one, &again), Comparison::Identical);
        assert!(canonicalize(&one).is_some());
    }

    /// A relocation against an `L` label and the same place spelled as an offset from the
    /// section's first symbol resolve to the same relocation, and a different place does not.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn a_relocation_is_resolved_to_the_place_it_names() {
        let by_label = ".globl _f\n_f:\n    ret\nLhere:\n    ret\n.data\n_d:\n    .quad Lhere\n";
        let by_offset = ".globl _f\n_f:\n    ret\n    ret\n.data\n_d:\n    .quad _f+4\n";
        let elsewhere = ".globl _f\n_f:\n    ret\n    ret\n.data\n_d:\n    .quad _f+8\n";
        let a = canonicalize(&system_object(by_label, "r1").unwrap()).unwrap();
        let b = canonicalize(&system_object(by_offset, "r2").unwrap()).unwrap();
        let c = canonicalize(&system_object(elsewhere, "r3").unwrap()).unwrap();
        assert_eq!(a.sections[1].relocations, b.sections[1].relocations);
        assert_ne!(a.sections[1].relocations, c.sections[1].relocations);
    }

}

mod linker__linker__bundle_contents {
use crate::linker::bundle_contents::IOS_BRIDGE_LIBS;

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;
    use std::collections::BTreeSet;

    /// Reads a workflow file of this checkout.
    fn workflow(rel: &str) -> String {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(root.join(rel)).unwrap_or_else(|error| panic!("read {rel}: {error}"))
    }

    /// The bridge crates the shell command starting at the first `start` in `text` names with
    /// `-p`, following `\` line continuations to the command's last line.
    fn built_crates(text: &str, start: &str, rel: &str) -> BTreeSet<String> {
        let from = text.find(start).unwrap_or_else(|| panic!("{rel} has no `{start}`"));
        let mut command = String::new();
        for line in text[from..].lines() {
            let line = line.trim_end();
            command.push_str(line.trim_end_matches('\\'));
            command.push(' ');
            if !line.ends_with('\\') {
                break;
            }
        }
        command
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|pair| pair[0] == "-p")
            .map(|pair| pair[1].to_string())
            .collect()
    }

    /// The crate names of the declared iOS bridge set.
    fn declared_ios_crates() -> BTreeSet<String> {
        BRIDGES
            .iter()
            .filter(|bridge| IOS_BRIDGE_LIBS.contains(&bridge.lib_name))
            .map(|bridge| bridge.crate_name.to_string())
            .collect()
    }

    /// Every declared iOS bridge exists in the table.
    #[test]
    fn ios_bridges_are_table_entries() {
        for lib in IOS_BRIDGE_LIBS {
            assert!(BRIDGES.iter().any(|bridge| bridge.lib_name == *lib), "{lib} is not a bridge");
        }
        assert_eq!(declared_ios_crates().len(), IOS_BRIDGE_LIBS.len());
    }

    /// CI cross-builds exactly the declared iOS set, so the iOS link jobs exercise every
    /// archive the iOS bundles ship and nothing they do not.
    #[test]
    fn ci_cross_builds_exactly_the_ios_bundle_set() {
        let rel = ".github/workflows/ci-build-ios.yml";
        let body = workflow(rel);
        let built = built_crates(&body, "cargo build --locked --profile \"$cargo_profile\" --target \"$triple\"", rel);
        assert_eq!(built, declared_ios_crates(), "{rel} drifted from IOS_BRIDGE_LIBS");
    }

    /// The release builds its iOS bundles through that same producer, in the release profile,
    /// so the bundles carry exactly the declared iOS set.
    #[test]
    fn release_builds_the_ios_bundles_through_the_ci_producer() {
        let rel = ".github/workflows/release.yml";
        let body = workflow(rel);
        let call = body
            .find("uses: ./.github/workflows/ci-build-ios.yml")
            .unwrap_or_else(|| panic!("{rel} does not build iOS archives through ci-build-ios.yml"));
        let with = &body[call..body[call..].find("\n\n").map_or(body.len(), |end| call + end)];
        assert!(with.contains("profile: release"), "{rel} must build the iOS archives in the release profile");
        assert!(!body.contains("cargo build"), "{rel} must not build bridge archives itself");
    }

    /// A host bundle carries every bridge plus the curl-aware magician; an iOS bundle carries
    /// only the declared set.
    #[test]
    fn host_bundles_carry_every_bridge() {
        let host = bundle_archives(Target::parse("linux-x86_64").expect("target"));
        assert_eq!(host.len(), BRIDGES.len() + 1);
        assert!(host.iter().any(|archive| archive.file_name == "libelephc_magician_curl.a"));
        let ios = bundle_archives(Target::parse("ios-arm64").expect("target"));
        assert_eq!(ios.len(), IOS_BRIDGE_LIBS.len());
        assert!(ios.iter().all(|archive| IOS_BRIDGE_LIBS.contains(&archive.lib_name)));
    }

}

mod linker__linker__bridges {
use crate::linker::bridges::rebuild_replaces;
use crate::linker::bridges::rebuild_output_dir;
use crate::linker::bridges::{ffi_archive_has_fixture_symbol, BridgeStaticlib, any_file_newer_than};

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// Every bridge must be built and archived by CI, or its shards cannot link.
    ///
    /// A shard runs from a nextest archive with no source tree, so a bridge missing from
    /// either list fails at link time on CI while passing locally, where the compiler
    /// builds bridges on demand.
    #[test]
    fn every_bridge_is_built_and_archived_by_ci() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workflow = std::fs::read_to_string(root.join(".github/workflows/ci.yml"))
            .expect("read ci workflow");
        let archive = std::fs::read_to_string(root.join(".config/nextest.toml"))
            .expect("read nextest config");
        for bridge in BRIDGES {
            assert!(
                workflow.contains(&format!("-p {}", bridge.crate_name)),
                "{} is missing from BRIDGE_CRATES in .github/workflows/ci.yml",
                bridge.crate_name
            );
            assert!(
                archive.contains(&format!("debug/lib{}.a", bridge.lib_name)),
                "lib{}.a is missing from the archive include list in .config/nextest.toml",
                bridge.lib_name
            );
        }
    }

    /// The stale FFI archive guard recognizes the test-only fixture symbol in an archive.
    #[test]
    fn ffi_archive_fixture_marker_is_detected() {
        let dir = scratch("ffi_fixture_marker");
        let with = dir.join("with.a");
        let without = dir.join("without.a");
        std::fs::write(&with, b"prefix elephc_ffi_bug79096 suffix").expect("write marker archive");
        std::fs::write(&without, b"ordinary archive").expect("write clean archive");
        assert!(ffi_archive_has_fixture_symbol(&with));
        assert!(!ffi_archive_has_fixture_symbol(&without));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Creates an empty directory unique across parallel test threads.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc_bridges_{}_{}_{:?}",
            name,
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Restores the command line's locator on this test thread when dropped.
    struct ActiveLocator;

    impl ActiveLocator {
        /// Installs `locator` for the rest of the test.
        fn install(locator: BridgeLocator) -> Self {
            locator::set_active(locator);
            Self
        }
    }

    impl Drop for ActiveLocator {
        /// Puts back the command line's discovery.
        fn drop(&mut self) {
            locator::set_active(BridgeLocator::Discover);
        }
    }

    /// Explicit directories replace discovery: the first one holding the archive answers, and a
    /// missing archive is reported with exactly those directories and no override advice.
    #[test]
    fn explicit_bridge_directories_replace_discovery() {
        let root = scratch("explicit_directories");
        let (first, second) = (root.join("first"), root.join("second"));
        std::fs::create_dir_all(&first).expect("create first");
        std::fs::create_dir_all(&second).expect("create second");
        let archive = second.join("libelephc_crypto.a");
        std::fs::write(&archive, b"!<arch>\n").expect("write archive");
        let _locator = ActiveLocator::install(BridgeLocator::Directories(vec![first.clone(), second.clone()]));

        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        assert_eq!(crypto.archive_path().expect("found in the second directory"), archive);

        let tls = bridge_for_library("elephc_tls").expect("tls bridge");
        let error = tls.archive_path().expect_err("tls is in neither directory");
        let LinkError::MissingBridge { archive, env_var, searched, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(archive.as_deref(), Some("libelephc_tls.a"));
        assert!(env_var.is_none(), "a library compilation has no environment override to suggest");
        assert_eq!(searched, &vec![first.display().to_string(), second.display().to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With bridges unavailable every lookup fails without searching, naming the archive.
    #[test]
    fn unavailable_bridges_fail_without_searching() {
        let _locator = ActiveLocator::install(BridgeLocator::Unavailable);
        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        let error = crypto.archive_path().expect_err("bridges are unavailable");
        let LinkError::MissingBridge { archive, searched, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(archive.as_deref(), Some("libelephc_crypto.a"));
        assert!(searched.is_empty());
    }

    /// The source-tree locator searches only the compiler's own Cargo output directories and
    /// ignores the per-bridge environment override. Those directories follow
    /// `CARGO_TARGET_DIR`, which may lie outside the tree, so they are compared with the
    /// locator's own list rather than with the tree's path; only the library's build directory
    /// is always inside it.
    #[test]
    fn source_tree_locator_searches_only_the_compiler_tree() {
        let _locator = ActiveLocator::install(BridgeLocator::SourceTree);
        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        assert!(crypto.override_dir().is_none());
        let tree = locator::compiler_source_tree();
        let searched = crypto.archive_search_dirs();
        assert_eq!(searched, locator::source_tree_output_dirs(&tree));
        assert!(searched[0].starts_with(locator::library_bridge_target_dir(&tree)));
        assert_eq!(crypto.find_workspace(), Some(tree));
    }

    /// The checkout root is found from a nested starting point, and absent trees answer `None`.
    ///
    /// This is what lets an elephc invoked from a temp directory — every integration test —
    /// still locate the crates it was built from, by asking its own executable path.
    #[test]
    fn ancestor_carrying_finds_the_checkout_root() {
        let root = scratch("workspace");
        let manifest = "crates/elephc-magician/Cargo.toml";
        std::fs::create_dir_all(root.join("crates/elephc-magician")).expect("create crate dir");
        std::fs::write(root.join(manifest), "[package]").expect("write manifest");
        let nested = root.join("deep/deeper");
        std::fs::create_dir_all(&nested).expect("create nested dir");

        assert_eq!(
            BridgeStaticlib::ancestor_carrying(&nested, manifest).as_deref(),
            Some(root.as_path())
        );
        assert!(BridgeStaticlib::ancestor_carrying(&scratch("bare"), manifest).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Verifies shared Cargo target directories cannot redirect bridge discovery to another worktree.
    #[test]
    fn bridge_workspace_prefers_the_compiler_manifest_checkout() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        assert_eq!(
            bridge.find_workspace().as_deref(),
            Some(Path::new(env!("CARGO_MANIFEST_DIR")))
        );
    }

    /// Staleness is decided by modification time, and a nested `target/` never counts.
    ///
    /// The `target/` exclusion is what keeps the check from seeing the bridge's own build
    /// output as a reason to rebuild it, which would make every link rebuild forever.
    #[test]
    fn any_file_newer_than_ignores_build_output() {
        let root = scratch("staleness");
        std::fs::write(root.join("lib.rs"), "// source").expect("write source");
        let source_time = std::fs::metadata(root.join("lib.rs"))
            .and_then(|meta| meta.modified())
            .expect("read source mtime");

        assert!(any_file_newer_than(&root, std::time::SystemTime::UNIX_EPOCH));
        assert!(!any_file_newer_than(&root, source_time));

        let output = scratch("staleness_output");
        std::fs::create_dir_all(output.join("target")).expect("create target dir");
        std::fs::write(output.join("target/libx.a"), "archive").expect("write archive");
        assert!(!any_file_newer_than(
            &output,
            std::time::SystemTime::UNIX_EPOCH
        ));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&output);
    }

    /// A shared crate the bridge depends on by path counts as one of the bridge's own sources.
    ///
    /// Regression for issue #1204. `ksort()` gained its `$flags` parameter in the SHARED
    /// builtin contract; the magician's eval dispatch is generated from that contract but
    /// nothing under `crates/elephc-magician` changed. Walking only the bridge's own directory
    /// therefore called a pre-change `libelephc_magician.a` fresh, linked it, and the compiled
    /// program answered `Fatal error: eval() runtime failed` for a two-argument `ksort()`
    /// inside `eval()`.
    ///
    /// The edited source receives an explicit later timestamp because some CI overlay
    /// filesystems assign the same timestamp to consecutive writes.
    #[test]
    fn staleness_follows_the_bridges_path_dependencies() {
        let bridge = bridge_for_library("elephc_magician").expect("magician bridge");
        let workspace = scratch("staleness_path_deps");
        let bridge_dir = workspace.join("crates").join(bridge.crate_name);
        let shared_dir = workspace.join("crates/elephc-builtin-contract");
        let shared_source = shared_dir.join("src/lib.rs");
        std::fs::create_dir_all(bridge_dir.join("src")).expect("create bridge crate");
        std::fs::create_dir_all(shared_dir.join("src")).expect("create shared crate");
        std::fs::write(
            bridge_dir.join("Cargo.toml"),
            "[package]\nname = \"elephc-magician\"\n\n\
             [dependencies]\nelephc-builtin-contract = { path = \"../elephc-builtin-contract\" }\n",
        )
        .expect("write bridge manifest");
        std::fs::write(bridge_dir.join("src/lib.rs"), "// bridge").expect("write bridge source");
        std::fs::write(&shared_source, "// shared").expect("write shared source");

        // Written last, so nothing in either crate is newer than the archive yet.
        let archive = workspace.join("libelephc_magician.a");
        std::fs::write(&archive, "archive").expect("write archive");
        let archive_time = std::fs::metadata(&archive)
            .and_then(|metadata| metadata.modified())
            .expect("read archive mtime");
        assert!(
            !bridge.sources_are_newer_than(&workspace, &archive),
            "an archive newer than every source must not be called stale"
        );

        std::fs::write(&shared_source, "// shared, edited").expect("rewrite shared source");
        std::fs::File::options()
            .write(true)
            .open(&shared_source)
            .and_then(|source| {
                source.set_times(
                    std::fs::FileTimes::new()
                        .set_modified(archive_time + std::time::Duration::from_secs(1)),
                )
            })
            .expect("set edited source mtime");
        assert!(
            bridge.sources_are_newer_than(&workspace, &archive),
            "an edit to a path dependency must make the archive stale"
        );

        let _ = std::fs::remove_dir_all(&workspace);
    }

    /// Only an archive in the directory the rebuild writes to is ever rebuilt.
    ///
    /// Regression for CI shards, which link the bridges unpacked beside the archived compiler
    /// while their fresh checkout makes every source look newer. Each shard's first link of a
    /// bridge started a from-scratch `cargo build` into the checkout's empty `target/` that
    /// could never refresh the archive actually linked; once the dev profile was optimized,
    /// that build outlasted the slow-test limit on macOS runners and every retry restarted it.
    #[test]
    fn a_rebuild_only_answers_for_the_archive_it_would_replace() {
        let workspace = scratch("rebuild_target");
        let output_dir = workspace.join("target/debug");
        let unpacked_dir = scratch("rebuild_unpacked").join("target/debug");
        std::fs::create_dir_all(&output_dir).expect("create output dir");
        std::fs::create_dir_all(&unpacked_dir).expect("create unpacked dir");

        assert!(rebuild_replaces(&output_dir.join("libelephc_magician.a"), &output_dir));
        assert!(rebuild_replaces(
            &workspace.join("target/debug/../debug/libelephc_magician.a"),
            &output_dir
        ));
        assert!(!rebuild_replaces(&unpacked_dir.join("libelephc_magician.a"), &output_dir));
        assert!(!rebuild_replaces(
            &output_dir.join("libelephc_magician.a"),
            &workspace.join("target/absent")
        ));

        let _ = std::fs::remove_dir_all(&workspace);
        let _ = std::fs::remove_dir_all(unpacked_dir.parent().and_then(Path::parent).unwrap());
    }

    /// A source-tree compilation copies the curl-aware magician it builds into a directory its
    /// own lookup searches, rather than beside the embedding executable it never looks in.
    #[test]
    fn source_tree_curl_magician_is_copied_where_it_is_looked_for() {
        let _locator = ActiveLocator::install(BridgeLocator::SourceTree);
        let magician = BRIDGES
            .iter()
            .find(|bridge| bridge.lib_name == "elephc_magician")
            .expect("the magician bridge is in the table");
        let destination = magician.magician_curl_destination_dir(Path::new("/elsewhere"), false);
        assert_eq!(destination, magician.archive_search_dirs()[0]);
    }

    /// A library compilation builds a bridge in its own target directory, searched first and
    /// written by the rebuild, so a `build.rs` calling the library never runs a nested `cargo
    /// build` that waits for the lock its own build holds. The command line keeps Cargo's
    /// inherited target directory.
    #[test]
    fn library_compilations_build_bridges_in_their_own_target_dir() {
        let crypto = BRIDGES
            .iter()
            .find(|bridge| bridge.lib_name == "elephc_crypto")
            .expect("the crypto bridge is in the table");
        let tree = locator::compiler_source_tree();
        let library = locator::library_bridge_target_dir(&tree);
        let arguments = |command: &Command| -> Vec<String> {
            command.get_args().map(|argument| argument.to_string_lossy().into_owned()).collect()
        };

        let source_tree = ActiveLocator::install(BridgeLocator::SourceTree);
        let command = crypto.staticlib_command(&tree);
        let built = arguments(&command);
        let position = built.iter().position(|argument| argument == "--target-dir")
            .expect("a library build names its target directory");
        assert_eq!(Path::new(&built[position + 1]), library);
        assert!(rebuild_output_dir(&tree).starts_with(&library));
        assert_eq!(crypto.archive_search_dirs()[0], rebuild_output_dir(&tree));
        drop(source_tree);

        let _discover = ActiveLocator::install(BridgeLocator::Discover);
        assert!(!arguments(&crypto.staticlib_command(&tree)).iter().any(|argument| argument == "--target-dir"));
        assert!(!rebuild_output_dir(&tree).starts_with(&library));
    }

    /// A compilation that needs an archive another thread is rebuilding waits for that rebuild,
    /// and does not start a second one.
    #[test]
    fn concurrent_compilations_wait_for_a_running_rebuild() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Barrier};
        let finished = Arc::new(AtomicBool::new(false));
        let inside = Arc::new(Barrier::new(2));
        let first = {
            let (finished, inside) = (Arc::clone(&finished), Arc::clone(&inside));
            std::thread::spawn(move || {
                rebuild_once("test-concurrent-rebuild", || {
                    inside.wait();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    finished.store(true, Ordering::SeqCst);
                })
            })
        };
        inside.wait();
        let ran_again = rebuild_once("test-concurrent-rebuild", || panic!("the rebuild runs once"));
        assert!(!ran_again);
        assert!(finished.load(Ordering::SeqCst), "returned before the running rebuild finished");
        assert!(first.join().expect("the rebuilding thread finishes"));
    }

    /// Under the library collector a failed bridge build's cargo text becomes a diagnostic, and a
    /// successful build's text is dropped.
    #[test]
    fn bridge_cargo_output_joins_the_library_diagnostics() {
        let guard = elephc_core::errors::sink::begin_collecting();
        let failed = run_bridge_cargo(Command::new("sh").args(["-c", "echo compiling; echo 'error: boom' >&2; exit 3"]))
            .expect("sh runs");
        assert!(!failed);
        let succeeded = run_bridge_cargo(Command::new("sh").args(["-c", "echo finished"])).expect("sh runs");
        assert!(succeeded);
        let collected = guard.take();
        assert_eq!(collected.len(), 1, "{collected:?}");
        match &collected[0] {
            elephc_core::errors::sink::Collected::Line { text, .. } => {
                assert!(text.contains("compiling") && text.contains("error: boom"), "{text}");
            }
            other => panic!("expected cargo's text as a line, got {other:?}"),
        }
    }

    /// A rebuild supersedes an archive it replaces, or one found in a directory searched after
    /// the rebuild's own, even before the rebuild has created that directory; an archive found
    /// before the rebuild's directory, or where the rebuild never writes, is left alone.
    #[test]
    fn rebuild_supersedes_archives_found_after_its_output() {
        let root = scratch("supersedes");
        let (debug, release) = (root.join("target/debug"), root.join("target/release"));
        std::fs::create_dir_all(&release).expect("release dir");
        let archive = release.join("libelephc_crypto.a");
        std::fs::write(&archive, b"!<arch>\n").expect("archive");
        let searched = vec![debug.clone(), release.clone()];
        assert!(rebuild_supersedes(&archive, &debug, &searched), "debug output is searched first");
        assert!(rebuild_supersedes(&archive, &release, &searched), "the rebuild replaces it");
        let reversed = vec![release.clone(), debug.clone()];
        assert!(!rebuild_supersedes(&archive, &debug, &reversed), "the release archive is still found first");
        assert!(!rebuild_supersedes(&archive, &root.join("elsewhere"), &searched), "the rebuild writes elsewhere");

        // A library compilation's output sits two levels below `target/` and does not exist
        // until its first rebuild, yet it is searched before the checkout's own output.
        let library = root.join("target/elephc-library-bridges/debug");
        std::fs::create_dir_all(&debug).expect("debug dir");
        let checkout_archive = debug.join("libelephc_crypto.a");
        std::fs::write(&checkout_archive, b"!<arch>\n").expect("archive");
        let library_first = vec![library.clone(), debug.clone(), release.clone()];
        assert!(
            rebuild_supersedes(&checkout_archive, &library, &library_first),
            "the library output the rebuild creates is searched first"
        );
        let vendored = root.join("vendor");
        std::fs::create_dir_all(&vendored).expect("vendor dir");
        let outside = vendored.join("libelephc_crypto.a");
        std::fs::write(&outside, b"!<arch>\n").expect("archive");
        assert!(
            !rebuild_supersedes(&outside, &library, &library_first),
            "an archive outside the searched directories is left alone"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Publishing an archive replaces the destination by rename, not by rewriting it in place, and
    /// leaves no temporary file; a failed copy leaves the previous archive untouched.
    #[cfg(unix)]
    #[test]
    fn archives_are_published_by_rename() {
        use std::os::unix::fs::MetadataExt;
        let root = scratch("publish");
        let (built, destination) = (root.join("built.a"), root.join("libelephc_magician_curl.a"));
        std::fs::write(&built, b"new archive").expect("built");
        std::fs::write(&destination, b"old archive").expect("previous");
        let previous = std::fs::metadata(&destination).expect("previous metadata").ino();
        assert!(publish_archive(&root.join("absent.a"), &destination).is_err());
        assert_eq!(std::fs::read(&destination).expect("previous survives"), b"old archive");
        publish_archive(&built, &destination).expect("publish");
        assert_eq!(std::fs::read(&destination).expect("published"), b"new archive");
        assert_ne!(std::fs::metadata(&destination).expect("metadata").ino(), previous, "replaced by rename");
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .expect("list")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".partial"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The rebuild targets Cargo's own output directory for a build run in the workspace.
    ///
    /// `CARGO_BUILD_TARGET` is inherited by the rebuild, so leaving its directory out made a
    /// stale bridge look like one the rebuild could not refresh, and link unrebuilt.
    #[test]
    fn the_rebuild_output_dir_follows_cargo() {
        for (target_dir, build_target, release, expected) in [
            ("", "", false, "/checkout/target/debug"),
            ("", "", true, "/checkout/target/release"),
            ("out", "", false, "/checkout/out/debug"),
            ("/shared", "", true, "/shared/release"),
            ("", "aarch64-apple-darwin", false, "/checkout/target/aarch64-apple-darwin/debug"),
            ("/shared", "x86_64-unknown-linux-gnu", true, "/shared/x86_64-unknown-linux-gnu/release"),
            ("", "specs/custom.json", false, "/checkout/target/custom/debug"),
        ] {
            assert_eq!(
                cargo_output_dir(
                    Path::new("/checkout"),
                    Some(OsStr::new(target_dir)),
                    Some(OsStr::new(build_target)),
                    release,
                ),
                Path::new(expected)
            );
        }
        assert_eq!(
            cargo_output_dir(Path::new("/checkout"), None, None, false),
            Path::new("/checkout/target/debug")
        );
    }

    /// The manifest walk reads the three dependency kinds and ignores registry dependencies.
    #[test]
    fn path_dependency_dirs_reads_only_path_dependencies() {
        let crate_dir = scratch("path_deps");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\n\n\
             [dependencies]\nlibc = \"0.2\"\na = { path = \"../a\" }\n\n\
             [dev-dependencies]\nb = { path = \"../b\" }\n\n\
             [build-dependencies]\nc = { path = \"../c\" }\n\n\
             [target.'cfg(unix)'.dependencies]\nd = { path = \"../d\" }\n",
        )
        .expect("write manifest");

        let mut found: Vec<String> = path_dependency_dirs(&crate_dir, &crate_dir, None)
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .collect();
        found.sort();
        assert_eq!(found, vec!["a", "b", "c", "d"]);

        let _ = std::fs::remove_dir_all(&crate_dir);
    }

    /// The directories a bridge declares as embedded inputs are walked like its dependencies.
    #[test]
    fn path_dependency_dirs_includes_declared_inputs() {
        let crate_dir = scratch("declared_inputs");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\n\n[package.metadata.elephc]\ninputs = [\"../../shared/tz\"]\n",
        )
        .expect("write manifest");
        assert_eq!(path_dependency_dirs(&crate_dir, &crate_dir, None), vec![crate_dir.join("../../shared/tz")]);
        let _ = std::fs::remove_dir_all(&crate_dir);
    }

    /// A `{ workspace = true }` dependency resolves to the path the workspace root declares,
    /// relative to that root; an inherited registry dependency, or one the root does not
    /// declare, contributes nothing.
    #[test]
    fn path_dependency_dirs_resolves_workspace_dependencies() {
        let root = scratch("workspace_deps");
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/w\"]\n\n\
             [workspace.dependencies]\ne = { path = \"crates/e\", version = \"1.0.0\" }\n\
             serde = \"1\"\n",
        )
        .expect("write workspace manifest");
        let crate_dir = root.join("crates").join("w");
        std::fs::create_dir_all(&crate_dir).expect("member dir");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"w\"\n\n\
             [dependencies]\ne = { workspace = true }\nserde = { workspace = true }\n\
             missing = { workspace = true }\n",
        )
        .expect("write member manifest");
        let inherited = workspace_dependencies(&root);
        assert_eq!(
            path_dependency_dirs(&crate_dir, &root, inherited.as_ref()),
            vec![root.join("crates/e")]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The pcntl bridge reaches `elephc-process-context` only through `{ workspace = true }`,
    /// so an edit there must reach the walk that decides whether its archive is stale.
    #[test]
    fn bridge_walk_follows_the_repository_workspace_dependencies() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        let inherited = workspace_dependencies(workspace);
        let dirs = path_dependency_dirs(&workspace.join("crates/elephc-pcntl"), workspace, inherited.as_ref());
        assert!(dirs.contains(&workspace.join("crates/elephc-process-context")), "{dirs:?}");
    }

    /// A wrapper crate that compiles another crate's `[lib].path` source is watched too.
    ///
    /// Changes to a source reached through `[lib].path` invalidate the wrapper archive
    /// the same way as changes to a declared path dependency.
    #[test]
    fn path_dependency_dirs_follows_an_external_lib_path() {
        let root = scratch("external_lib_path");
        std::fs::create_dir_all(root.join("shared/src")).expect("shared src dir");
        std::fs::write(
            root.join("shared/Cargo.toml"),
            "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
        )
        .expect("write shared manifest");
        std::fs::write(root.join("shared/src/lib.rs"), "").expect("write shared lib");
        std::fs::create_dir_all(root.join("wrapper")).expect("wrapper dir");
        std::fs::write(
            root.join("wrapper/Cargo.toml"),
            "[package]\nname = \"wrapper\"\nversion = \"0.1.0\"\n\n\
             [lib]\npath = \"../shared/src/lib.rs\"\n",
        )
        .expect("write wrapper manifest");

        let found: Vec<String> = path_dependency_dirs(&root.join("wrapper"), &root, None)
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(found, vec!["shared"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every bridge crate must appear in the lists CI, the Docker scripts and the
    /// release and nightly workflows build.
    ///
    /// The archives are produced by explicit `cargo build -p …` lists that live
    /// outside Rust, and `cargo test` alone never emits a staticlib. So a bridge
    /// added to the table above but not to those lists compiles fine, passes
    /// review, and then fails only in CI with `required Elephc bridge X could not be
    /// found` — which is exactly how `elephc-instr` and `elephc-probe` shipped
    /// unbuildable. Deriving the expectation from the table is the point: the next
    /// bridge is covered without anyone remembering this test exists.
    ///
    /// `release.yml` was the list nobody checked, and it is the one users meet:
    /// it built eight of eleven, so every published tarball carried a compiler
    /// that refused `--with-monitoring`. `nightly.yml` ships to users too, and
    /// nobody watches an unattended 03:00 build, so it is held to the same list.
    #[test]
    fn every_bridge_crate_is_in_the_build_lists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let lists = [
            ".github/workflows/ci-build-host.yml",
            ".github/actions/build-release-artifacts/action.yml",
            "scripts/test-linux-arm64.sh",
            "scripts/test-linux-x86_64.sh",
        ];
        for rel in [".github/workflows/release.yml", ".github/workflows/nightly.yml"] {
            let body = std::fs::read_to_string(root.join(rel)).expect("read publishing workflow");
            assert!(body.contains("/.github/actions/build-release-artifacts"),
                "{rel} must use the shared release build producer");
        }
        for rel in lists {
            let path = root.join(rel);
            let Ok(body) = std::fs::read_to_string(&path) else {
                panic!("cannot read {rel}; the build lists moved");
            };
            for bridge in BRIDGES {
                assert!(
                    body.contains(&format!("-p {}", bridge.crate_name)),
                    "{rel} never builds `{}`, so linking with --{} fails there",
                    bridge.crate_name,
                    bridge.flag_name
                );
            }
        }
    }

    /// Every bridge's staticlib must also be listed in the nextest archive.
    ///
    /// Building a bridge and shipping it to the machine that runs the tests are
    /// two different lists, and having the first without the second is the worse
    /// half: the archive job goes green, and the failure lands in a sharded test
    /// job as `required Elephc bridge X could not be found` — nowhere near the
    /// file that forgot it. That is exactly how `elephc_instr` reached CI:
    /// present in `BRIDGE_CRATES`, absent from the archive, so every shard that
    /// compiled a monitored program failed on a platform-shaped error message
    /// for a config-shaped mistake.
    ///
    /// Derived from `BRIDGES` rather than pinned, so a twelfth bridge cannot be
    /// half-registered.
    #[test]
    fn every_bridge_staticlib_is_in_the_nextest_archive() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".config/nextest.toml";
        let Ok(body) = std::fs::read_to_string(root.join(rel)) else {
            panic!("cannot read {rel}; the archive list moved");
        };
        for bridge in BRIDGES {
            let entry = format!("debug/{}", bridge.archive_filename());
            assert!(
                body.contains(&entry),
                "{rel} never archives `{}`, so a sharded run compiling with --{} \
                 fails with `required Elephc bridge {} could not be found`",
                bridge.archive_filename(),
                bridge.flag_name,
                bridge.lib_name
            );
        }
    }

    /// Every bridge's staticlib must be PACKED into both shipping channels.
    ///
    /// Building it and shipping it are two lists again, and here the second one
    /// is what a user receives: the archive is resolved from the directory the
    /// compiler lives in (or its sibling `lib/`, which is the Homebrew layout),
    /// so an installed elephc finds only what was packed. Eight of eleven were —
    /// `elephc_probe`, `elephc_instr` and `elephc_magician` were in none of the
    /// three lists — so every published release answered `elephc
    /// --with-monitoring app.php` with `required Elephc bridge elephc_instr could
    /// not be found`: a whole feature that worked in every checkout and
    /// throughout CI, and in no release at all. `elephc_magician` had been
    /// missing since before v0.26.4.
    ///
    /// Nothing that runs inside this repository can notice that, because the
    /// archives are always present in `target/`. Only the shipped artifact is
    /// short, so the packing lists themselves are what have to be checked — and
    /// checked SEPARATELY: the tarball and the Homebrew formula are two lists in
    /// one file, and a name present in one reads as present to any test that
    /// searches the whole file.
    #[test]
    fn every_bridge_staticlib_ships_in_the_release_tarball() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".github/workflows/release.yml";
        let Ok(body) = std::fs::read_to_string(root.join(rel)) else {
            panic!("cannot read {rel}; the release packaging moved");
        };
        let marker = "Update Homebrew tap";
        let split = body
            .find(marker)
            .unwrap_or_else(|| panic!("{rel} no longer has an `{marker}` step to split on"));
        let (tarball, formula) = body.split_at(split);
        for bridge in BRIDGES {
            let archive = bridge.archive_filename();
            assert!(
                tarball.contains(&archive),
                "{rel} never packs `{archive}` into the tarball, so an elephc \
                 installed from a release fails --{} with `required Elephc bridge \
                 {} could not be found`",
                bridge.flag_name,
                bridge.lib_name
            );
            assert!(
                formula.contains(&format!("lib.install \"{archive}\"")),
                "{rel} never installs `{archive}` in the Homebrew formula, so an \
                 elephc installed with brew fails --{} with `required Elephc \
                 bridge {} could not be found`",
                bridge.flag_name,
                bridge.lib_name
            );
        }
    }

    /// Every bridge cross-built by `ci-build-ios.yml` must also be published in its
    /// artifact file list; a bridge can compile successfully and still be missing from
    /// every restored iOS link job.
    #[test]
    fn every_ios_bridge_build_is_published_in_the_artifact() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".github/workflows/ci-build-ios.yml";
        let body = std::fs::read_to_string(root.join(rel)).expect("read ci-build-ios workflow");
        let build_start = body
            .find("cargo build --locked --profile \"$cargo_profile\" --target \"$triple\"")
            .unwrap_or_else(|| panic!("{rel} has no cross-target bridge build"));
        let build_tail = &body[build_start..];
        let build_end = build_tail
            .find("echo \"triple=")
            .unwrap_or_else(|| panic!("{rel} bridge build has no closing echo"));
        let build = &build_tail[..build_end];
        let files_start = body
            .find("files: |")
            .unwrap_or_else(|| panic!("{rel} has no iOS artifact file list"));
        let files = &body[files_start..];
        for bridge in BRIDGES {
            if build.contains(&format!("-p {}", bridge.crate_name)) {
                let archive = format!("lib{}.a", bridge.lib_name);
                assert!(
                    files.contains(&archive),
                    "{rel} builds {} but never publishes `{archive}`",
                    bridge.crate_name
                );
            }
        }
    }

    /// The workflows that publish an artifact must actually run the packaging probe.
    ///
    /// Every other packaging test here checks one list against the bridge
    /// table, and all of them pass on a tarball nobody ever unpacks: they prove
    /// the packing list NAMES each archive, not that the archive arrived beside
    /// the binary. `scripts/verify-release-artifact.sh` is what closes that —
    /// it unpacks the tarball, asks the compiler inside it for its capabilities
    /// and holds it to them — and it closes nothing if the step that runs it is
    /// dropped from the workflow that publishes.
    #[test]
    fn the_publishing_workflows_run_the_packaging_probe() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let probe = "scripts/verify-release-artifact.sh";
        assert!(
            root.join(probe).is_file(),
            "{probe} is missing; the shipped artifact is checked by nothing"
        );
        for rel in [
            ".github/workflows/release.yml",
            ".github/workflows/nightly.yml",
        ] {
            let Ok(body) = std::fs::read_to_string(root.join(rel)) else {
                panic!("cannot read {rel}; the publishing workflows moved");
            };
            assert!(
                body.contains(probe),
                "{rel} publishes an artifact without running {probe}, so a \
                 bridge missing from the tarball ships unnoticed again"
            );
            assert!(
                body.contains("uses: actions/cache@")
                    && body.contains("path: ${{ runner.temp }}/verify-native"),
                "{rel} runs {probe} without caching managed native packages, so \
                 a cold native add curl rebuilds openssl/libcurl from source \
                 on every nightly instead of reusing a verified cache"
            );
            assert!(
                body.contains("ELEPHC_NATIVE_CACHE=$RUNNER_TEMP/verify-native"),
                "{rel} caches native packages outside the execution image's shared cache"
            );
        }
        let script = std::fs::read_to_string(root.join(probe))
            .unwrap_or_else(|_| panic!("cannot read {probe}"));
        // The packages come from the packaged binary's own `native:` fields
        // (`crate::linker::native_packages`), never from a list in the script.
        let native_fields = script.find("native:*) native_packages=")
            .unwrap_or_else(|| panic!("{probe} must read native packages from --print-capabilities"));
        let native_loop = script.find("for native_package in $native_packages")
            .unwrap_or_else(|| panic!("{probe} must iterate the reported managed native packages"));
        let native_add = script.find("native add \"$native_package\"")
            .unwrap_or_else(|| panic!("{probe} must install each reported managed native package"));
        let bridge_compile = script.find("\"--with-$name\" probe.php")
            .unwrap_or_else(|| panic!("{probe} must compile each packed bridge probe"));
        assert!(native_fields < native_loop && native_loop < native_add && native_add < bridge_compile,
            "{probe} must read, install, then compile each bridge's packages in that order");
        for (bridge, package) in [("curl", "curl"), ("xml", "libxml2"), ("openssl", "openssl-crypto")] {
            assert!(
                !script.contains(&format!("{bridge}) native_packages="))
                    && !script.contains(&format!("native add {package}"))
                    && !script.contains(&format!("[ \"$name\" = \"{bridge}\" ]")),
                "{probe} hard-codes {bridge}'s native package again; the binary reports it"
            );
        }
        assert!(
            !script.contains("missing_native_package")
                && !script.contains("requires managed native package")
                && !script.contains("after native add"),
            "{probe} must not retry from a compiler FAIL / recovery line"
        );
        assert!(
            script.contains("needs no archive from this tarball"),
            "{probe} must keep the empty-archive skip for regex/mysqli"
        );
    }

    /// Verifies release artifacts also ship the curl-aware Magician variant.
    ///
    /// The ordinary bridge table names only `libelephc_magician.a`, but a program that
    /// combines eval with curl resolves Magician to the separately feature-built
    /// `libelephc_magician_curl.a`. Both the tarball and Homebrew layout must carry it.
    #[test]
    fn curl_aware_magician_staticlib_ships_in_both_release_channels() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".github/workflows/release.yml";
        let body = std::fs::read_to_string(root.join(rel)).expect("read release workflow");
        let marker = "Update Homebrew tap";
        let split = body
            .find(marker)
            .unwrap_or_else(|| panic!("{rel} no longer has an `{marker}` step to split on"));
        let (tarball, formula) = body.split_at(split);

        let producer = std::fs::read_to_string(root.join(".github/actions/build-release-artifacts/action.yml"))
            .expect("read shared release producer");
        assert!(
            tarball.contains("uses: ./.github/actions/build-release-artifacts")
                && producer.contains("-p elephc-magician --features curl")
                && tarball.contains("libelephc_magician_curl.a"),
            "{rel} must build and pack the curl-aware Magician archive"
        );
        assert!(
            formula.contains("lib.install \"libelephc_magician_curl.a\""),
            "{rel} must install the curl-aware Magician archive with Homebrew"
        );
    }

    /// Verifies every bridge flag maps back to the table's linker library name.
    #[test]
    fn crate_flags_map_back_to_bridge_names() {
        for bridge in BRIDGES {
            assert_eq!(bridge_lib_for_flag(bridge.flag_name), Some(bridge.lib_name));
        }
        assert_eq!(bridge_lib_for_flag("bogus"), None);
        assert_eq!(crate_flag_names().len(), BRIDGES.len());
        assert_eq!(bridge_lib_for_flag("reference"), Some("elephc_reference"));
        assert_eq!(archive_filename_for_flag("reference").as_deref(), Some("libelephc_reference.a"));
        assert!(php_extensions_for_lib("elephc_reference").is_empty());
    }

    /// Verifies adding a bridge requires an explicit, machine-audited monitoring decision.
    #[test]
    fn every_bridge_declares_a_monitoring_policy() {
        for bridge in BRIDGES {
            assert!(
                bridge.monitoring.is_reviewed(),
                "{} has no monitoring policy",
                bridge.lib_name
            );
            if let MonitoringPolicy::Infrastructure { reason } = bridge.monitoring {
                assert!(
                    !reason.trim().is_empty(),
                    "{} has an empty monitoring-policy reason",
                    bridge.lib_name
                );
            }
        }

        let pdo = bridge_for_library("elephc_pdo").expect("PDO bridge");
        assert!(matches!(
            pdo.monitoring,
            MonitoringPolicy::Io {
                kind: IoKind::Database,
                wait: WaitPolicy::Measured,
                trace_context: TraceContextPolicy::NotApplicable,
            }
        ));
        let curl = bridge_for_library("elephc_curl").expect("curl bridge");
        assert!(matches!(
            curl.monitoring,
            MonitoringPolicy::Io {
                kind: IoKind::Network,
                wait: WaitPolicy::Measured,
                trace_context: TraceContextPolicy::Automatic,
            }
        ));
    }

    /// Verifies representative bridge metadata and archive naming remain registered.
    #[test]
    fn representative_bridge_metadata_is_preserved() {
        let tls = bridge_for_library("elephc_tls").expect("TLS bridge");
        assert!(!tls.whole_archive);

        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        assert_eq!(crypto.crate_name, "elephc-crypto");
        assert_eq!(crypto.env_var, "ELEPHC_CRYPTO_LIB_DIR");
        assert_eq!(crypto.archive_filename(), "libelephc_crypto.a");
        assert!(!crypto.whole_archive);

        let pdo = bridge_for_library("elephc_pdo").expect("pdo bridge");
        assert_eq!(
            pdo.apple_frameworks,
            &["CoreFoundation", "SystemConfiguration"]
        );
        assert!(pdo.apple_libraries.is_empty());

        // The xml bridge's parser is the managed `libxml2` package (spliced in by
        // `pipeline::backend`, never by this table), and libxml2's encoding handlers
        // reference iconv — libc on glibc, a separate `libiconv.tbd` in every Apple SDK.
        let xml = bridge_for_library("elephc_xml").expect("xml bridge");
        assert_eq!(xml.crate_name, "elephc-xml");
        assert_eq!(xml.env_var, "ELEPHC_XML_LIB_DIR");
        assert_eq!(xml.archive_filename(), "libelephc_xml.a");
        assert!(!xml.whole_archive);
        assert!(xml.apple_frameworks.is_empty());
        assert_eq!(xml.apple_libraries, &["iconv"]);
        assert_eq!(xml.php_extensions, &["xml", "xmlwriter", "SimpleXML"]);

        let magician = bridge_for_library("elephc_magician").expect("eval bridge");
        assert_eq!(magician.crate_name, "elephc-magician");
        assert_eq!(magician.env_var, "ELEPHC_MAGICIAN_LIB_DIR");
        assert_eq!(magician.archive_filename(), "libelephc_magician.a");
        assert!(!magician.whole_archive);

        // `--with-curl` force-links the whole archive: a program that names no
        // `curl_*` function/class/constant (the ordinary pay-for-use detection path,
        // `src/curl_prelude/detect.rs`) but is compiled with the flag anyway references
        // no `elephc_curl_*` symbol at all, so a selective (non-whole-archive) link
        // would pull in nothing from the archive. The Apple link also needs the same
        // framework set as the crate's gated native tests (`crates/elephc-curl/build.rs`):
        // Security/CoreFoundation/CoreServices mirror curl 8.21's upstream
        // `APPLE_SECTRUST_LDFLAGS`, while SystemConfiguration satisfies macOS's
        // `SCDynamicStoreCopyProxies` reference (and is harmless on iOS, where that
        // source path is compiled out).
        let curl = bridge_for_library("elephc_curl").expect("curl bridge");
        assert_eq!(curl.crate_name, "elephc-curl");
        assert_eq!(curl.env_var, "ELEPHC_CURL_LIB_DIR");
        assert_eq!(curl.archive_filename(), "libelephc_curl.a");
        assert!(curl.whole_archive);
        assert!(curl.needs_libdl);
        assert_eq!(
            curl.apple_frameworks,
            &[
                "Security",
                "CoreFoundation",
                "CoreServices",
                "SystemConfiguration"
            ]
        );
        assert!(curl.apple_libraries.is_empty());
    }

    /// `apple_libraries` are bare linker names: no `-l`, no `lib` prefix, no extension.
    /// Anything else would render as `-l-liconv` or `-llibiconv.tbd` and fail the Apple
    /// link with a message that blames the SDK.
    #[test]
    fn apple_libraries_are_bare_linker_names() {
        for bridge in BRIDGES {
            for library in bridge.apple_libraries {
                assert!(
                    !library.is_empty()
                        && !library.starts_with("-l")
                        && !library.starts_with("lib")
                        && !library.contains('.')
                        && !library.contains('/'),
                    "{} declares a malformed Apple library `{library}`",
                    bridge.lib_name
                );
            }
        }
    }

    /// The xml bridge's `-liconv` is emitted on Apple targets only, AFTER the archives,
    /// and never on Linux — where glibc already carries iconv and a `-liconv` would fail
    /// the link outright (there is no such library to find).
    #[test]
    fn xml_bridge_apple_libraries_follow_the_archives_on_apple_only() {
        let executable = std::env::current_exe().expect("test executable path");
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("elephc_xml"),
            LinkItem::managed_archive("/cache/libxml2/lib/libelephc_libxml2_shim.a", "libxml2"),
            LinkItem::managed_archive("/cache/libxml2/lib/libxml2.a", "libxml2"),
        ]);

        let apple = resolve_with(&plan, &[], Platform::MacOS, |_| Ok(executable.clone()))
            .expect("xml bridge must resolve on Apple");
        let items = apple.plan.items();
        let iconv = items
            .iter()
            .position(|item| {
                matches!(item, LinkItem::NamedLibrary { name, origin: LinkOrigin::Runtime } if name == "iconv")
            })
            .expect("Apple link must name iconv");
        let last_archive = items
            .iter()
            .rposition(|item| matches!(item, LinkItem::StaticArchive { .. }))
            .expect("resolved plan carries archives");
        assert!(iconv > last_archive, "-liconv must trail every archive: {items:?}");
        assert_eq!(
            items
                .iter()
                .filter(|item| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv"))
                .count(),
            1,
            "iconv must be named exactly once"
        );

        let linux = resolve_with(&plan, &[], Platform::Linux, |_| Ok(executable.clone()))
            .expect("xml bridge must resolve on Linux");
        assert!(
            !linux
                .plan
                .items()
                .iter()
                .any(|item| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv")),
            "Linux must never link -liconv: {:?}",
            linux.plan.items()
        );
        assert!(linux.needs_libdl);
    }

    /// Two requested bridges declaring the same Apple library name it once, exactly like
    /// frameworks are deduplicated, so a future second `iconv` user cannot double-link.
    #[test]
    fn apple_libraries_are_deduplicated_across_bridges() {
        let mut metadata = BridgeLinkMetadata::new(Platform::MacOS);
        let xml = bridge_for_library("elephc_xml").expect("xml bridge");
        metadata.record(xml);
        metadata.record(xml);
        assert_eq!(metadata.apple_libraries, vec![LinkItem::named_runtime("iconv")]);

        let mut linux = BridgeLinkMetadata::new(Platform::Linux);
        linux.record(xml);
        assert!(linux.apple_libraries.is_empty());
        assert!(linux.needs_libdl);
    }

    /// A library the plan already names is not named again by a bridge declaring it.
    ///
    /// The checker requires `iconv` for every `eval()` program, and the magician bridge
    /// declares it too, so each such program linked `-liconv` twice and `ld` warned
    /// "ignoring duplicate libraries". The one kept is the bridge's, after the archives.
    #[test]
    fn a_library_the_plan_names_is_not_named_again_by_a_bridge() {
        let archive = std::env::current_exe().expect("test executable path");
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("iconv"),
            LinkItem::named_runtime("elephc_magician"),
        ]);
        let resolution = resolve_with(&plan, &[], Platform::MacOS, |_| Ok(archive.clone()))
            .expect("magician bridge must resolve on Apple");
        let items = resolution.plan.items();
        let named: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv"))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(named.len(), 1, "iconv must be named exactly once: {items:?}");
        let last_archive = items
            .iter()
            .rposition(|item| matches!(item, LinkItem::StaticArchive { .. }))
            .expect("resolved plan carries the magician archive");
        assert!(named[0] > last_archive, "-liconv must trail every archive: {items:?}");
    }

    /// Verifies automatic TLS linking stays lazy while `--with-tls` force-loads the archive.
    #[test]
    fn tls_whole_archive_is_reserved_for_explicit_forcing() {
        let archive = std::env::current_exe().expect("test executable path");
        let plan = LinkPlan::from_items(vec![LinkItem::named_runtime("elephc_tls")]);

        for (forced, expected_whole_archive) in [(&[][..], false), (&["elephc_tls".to_string()][..], true)] {
            let resolution = resolve_with(&plan, forced, Platform::MacOS, |_| Ok(archive.clone()))
                .expect("TLS bridge must resolve");
            assert!(resolution.plan.items().iter().any(|item| matches!(
                item,
                LinkItem::StaticArchive {
                    whole_archive,
                    origin: LinkOrigin::Bridge { name },
                    ..
                } if name == "elephc_tls" && *whole_archive == expected_whole_archive
            )));
        }
    }

    /// Verifies bridge progress selection and PHP extension reporting share the bridge table.
    #[test]
    fn bridge_reporting_metadata_matches_php_surface() {
        let libraries = vec![
            "pthread".to_string(),
            "elephc_tls".to_string(),
            "elephc_magician".to_string(),
        ];
        assert_eq!(
            bridges_in(&libraries),
            vec![("elephc_tls", "tls"), ("elephc_magician", "eval")]
        );
        assert_eq!(php_extensions_for_lib("elephc_tls"), ["openssl"]);
        // elephc_pdo backs two PHP surfaces (PDO, mysqli); reporting is
        // surface-based via `linked_php_surfaces`, never archive-based.
        assert!(php_extensions_for_lib("elephc_pdo").is_empty());
        assert_eq!(php_extensions_for_lib("elephc_crypto"), ["hash"]);
        assert_eq!(php_extensions_for_lib("elephc_bcmath"), ["bcmath"]);
        assert_eq!(php_extensions_for_lib("elephc_gmp"), ["gmp"]);
        assert_eq!(bridge_lib_for_flag("sysv"), Some("elephc_sysv"));
        assert_eq!(php_extensions_for_lib("elephc_sysv"), ["sysvmsg", "sysvsem", "sysvshm"]);
        assert_eq!(php_extensions_for_lib("elephc_random"), ["random"]);
        assert_eq!(php_extensions_for_lib("elephc_phar"), ["Phar"]);
        assert_eq!(php_extensions_for_lib("elephc_image"), ["gd"]);
        assert_eq!(php_extensions_for_lib("elephc_web"), ["session"]);
        assert_eq!(
            php_extensions_for_lib("elephc_pcntl"),
            ["pcntl", "posix"]
        );
        assert!(php_extensions_for_lib("elephc_tz").is_empty());
        assert!(php_extensions_for_lib("elephc_magician").is_empty());
        assert_eq!(php_extensions_for_lib("elephc_curl"), ["curl"]);
        assert!(php_extensions_for_lib("elephc_bogus").is_empty());
    }

    /// Verifies an already-resolved bridge archive still receives libdl and framework metadata.
    #[test]
    fn exact_bridge_archive_retains_table_driven_metadata() {
        let executable = std::env::current_exe().expect("test executable path");
        let archive = LinkItem::bridge_archive(executable, "elephc_pdo", false);
        let resolution = resolve_with(
            &LinkPlan::from_items(vec![archive.clone()]),
            &[],
            Platform::MacOS,
            |_| panic!("an exact bridge archive must not trigger discovery"),
        )
        .expect("exact bridge metadata must resolve");

        assert!(resolution.needs_libdl);
        assert_eq!(resolution.plan.items()[0], archive);
        assert!(resolution
            .plan
            .items()
            .contains(&LinkItem::Framework("CoreFoundation".to_string())));
        assert!(resolution
            .plan
            .items()
            .contains(&LinkItem::Framework("SystemConfiguration".to_string())));
    }

    /// Verifies bridge resolution keeps Magician as the sole provider of its embedded crates.
    #[test]
    fn magician_replaces_standalone_embedded_bridge_archives() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("elephc_crypto"),
            LinkItem::named_runtime("elephc_phar"),
            LinkItem::named_runtime("elephc_magician"),
        ]);
        let executable = std::env::current_exe().expect("test executable path");
        let resolution = resolve_with(&plan, &[], Platform::MacOS, |_| Ok(executable.clone()))
            .expect("embedded bridge plan must resolve");
        let bridge_names: Vec<&str> = resolution
            .plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive {
                    origin: LinkOrigin::Bridge { name },
                    ..
                } => Some(name.as_str()),
                LinkItem::StaticArchive { .. }
                | LinkItem::NamedLibrary { .. }
                | LinkItem::SearchPath(_)
                | LinkItem::Framework(_)
                | LinkItem::UndefinedSymbol { .. } => None,
            })
            .collect();

        assert_eq!(bridge_names, vec!["elephc_magician"]);
    }

    /// Verifies a missing named bridge returns a structured error instead of a `-l` fallback.
    #[test]
    fn missing_named_bridge_is_structured_error() {
        let plan = LinkPlan::from_items(vec![LinkItem::named_runtime("elephc_tls")]);
        let error = resolve_with(&plan, &[], Platform::Linux, |bridge| Err(bridge.missing_error()))
            .expect_err("missing bridge must fail before command rendering");

        assert_eq!(
            error,
            bridge_for_library("elephc_tls")
                .expect("tls bridge")
                .missing_error()
        );
    }

    /// Verifies exact archive paths report the path without unvisited fallback locations.
    #[test]
    fn invalid_archive_reports_exact_path_without_fallbacks() {
        let nonexistent = std::env::temp_dir().join(format!(
            "elephc-missing-bridge-{}/libelephc_tls.a",
            std::process::id()
        ));
        let missing = validate_archive_path("elephc_tls", nonexistent.clone()).unwrap_err().to_string();
        assert!(missing.contains(&nonexistent.display().to_string()));
        assert!(!missing.contains("looked in:"));
        assert!(!missing.contains("ELEPHC_TLS_LIB_DIR"));

        let directory = std::env::temp_dir();
        let invalid = validate_archive_path("elephc_tls", directory.clone()).unwrap_err().to_string();
        assert!(invalid.contains(&directory.display().to_string()));
        assert!(!invalid.contains("looked in:"));
    }

    /// A fallback-discovered bad archive retains its path, reached directories, and repair hint.
    #[test]
    fn invalid_discovered_archive_retains_reached_search_context() {
        let bridge = bridge_for_library("elephc_tls").expect("tls bridge");
        let directories = bridge.archive_search_dirs();
        let archive = directories[1].join(bridge.archive_filename());
        let error = bridge.invalid_discovered_archive_error(&archive);
        let LinkError::MissingBridge { searched, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(
            searched,
            &directories[..=1]
                .iter()
                .map(|directory| directory.display().to_string())
                .collect::<Vec<_>>()
        );
        let rendered = error.to_string();
        assert!(rendered.contains(&format!("needs: {}", archive.display())));
        assert!(rendered.contains(&format!("\n    {}", directories[0].display())));
        assert!(rendered.contains(&format!("\n    {}", directories[1].display())));
        // The directories after the match were never consulted, so none may be listed
        // (#1419): the full search list would otherwise pass the checks above.
        for later in directories[2..].iter().filter(|later| !directories[..=1].contains(later)) {
            let line = format!("    {}", later.display());
            assert!(
                !rendered.lines().any(|rendered_line| rendered_line == line),
                "a directory after the match must not be listed as searched, found {}:\n{}",
                later.display(),
                rendered
            );
        }
        assert!(rendered.contains("Replace invalid archive"));
        assert!(rendered.contains("ELEPHC_TLS_LIB_DIR"));

        let invalid_path = std::env::temp_dir();
        let invalid = bridge.validate_archive(invalid_path.clone()).unwrap_err().to_string();
        assert!(invalid.contains(&invalid_path.display().to_string()));
        assert!(invalid.contains("Replace invalid archive"));
    }

    /// Issue #517: the diagnostic has to say how to fix it, not just which bridge is gone.
    ///
    /// A binary copied out of its build tree fails here, and the archives simply have to
    /// travel with it — a fact the bare `required Elephc bridge \`elephc_web\`` line gave a
    /// user no way to discover. The message now names the archive, every directory that was
    /// actually consulted, and the override variable.
    ///
    /// The searched list is asserted to BE the one `find_archive` walks rather than a second
    /// copy of it: both read `archive_search_dirs`, so a candidate added to discovery cannot
    /// go unreported.
    #[test]
    fn missing_bridge_message_names_the_archive_the_search_and_the_override() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        let rendered = bridge.missing_error().to_string();

        assert!(rendered.contains("required Elephc bridge `elephc_web`"));
        assert!(rendered.contains("needs: libelephc_web.a"));
        assert!(rendered.contains("ELEPHC_WEB_LIB_DIR"));
        assert!(rendered.contains("--print-capabilities"));
        for directory in bridge.archive_search_dirs() {
            assert!(
                rendered.contains(&directory.display().to_string()),
                "the message must list every directory discovery checks, missing {}:\n{}",
                directory.display(),
                rendered
            );
        }
    }

    /// An override that short-circuited discovery must not be reported as a search that ran.
    ///
    /// `archive_path` returns on a non-empty `ELEPHC_<NAME>_LIB_DIR` BEFORE any fallback is
    /// consulted. Listing the fallbacks under "looked in" would claim a search that never
    /// happened, and the generic advice ("keep the archives next to the elephc binary") names
    /// a location this run will not read while the variable stays set — so someone with a
    /// perfectly good archive beside the binary follows the message and stays broken.
    #[test]
    fn invalid_override_message_names_the_override_and_not_the_untried_fallbacks() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        let directory = std::env::temp_dir().join(format!(
            "elephc-override-miss-{}",
            std::process::id()
        ));
        let error = bridge
            .validate_override_archive("libelephc_web.a", &directory)
            .expect_err("an override directory without the archive must fail");
        let rendered = error.to_string();

        assert!(rendered.contains("needs: libelephc_web.a"));
        assert!(rendered.contains(&directory.display().to_string()));
        assert!(
            rendered.contains("takes priority over every other location"),
            "the message must say the override is what stopped the search:\n{rendered}"
        );
        assert!(
            rendered.contains("unset ELEPHC_WEB_LIB_DIR"),
            "the message must offer unsetting the override as a way out:\n{rendered}"
        );
        assert!(
            !rendered.contains("keep the bridge archives next to the elephc binary"),
            "advice that the override would ignore must not be offered:\n{rendered}"
        );
        for fallback in bridge.archive_search_dirs() {
            assert!(
                !rendered.contains(&fallback.display().to_string()),
                "an untried fallback must not be reported as searched, found {}:\n{}",
                fallback.display(),
                rendered
            );
        }
    }

    /// An override entry that exists but is not a usable archive is reported as that
    /// invalid file, not as a missing one (#1418).
    ///
    /// An empty file, a directory, or a symbolic link (dangling or not) at
    /// `$ELEPHC_WEB_LIB_DIR/libelephc_web.a` rendered the missing-file advice, telling the
    /// user to put the archive where an entry already was.
    #[test]
    fn invalid_override_entry_is_reported_as_the_invalid_file() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        let filename = bridge.archive_filename();
        let base = std::env::temp_dir().join(format!(
            "elephc-override-invalid-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let target = base.join("real.a");
        let cases = ["empty", "directory", "dangling-link", "link"];
        for case in cases {
            std::fs::create_dir_all(base.join(case)).expect("create override fixture");
        }
        std::fs::write(&target, b"!<arch>\n").expect("create link target");
        std::fs::write(base.join("empty").join(&filename), b"").expect("create empty entry");
        std::fs::create_dir(base.join("directory").join(&filename)).expect("create directory entry");
        std::os::unix::fs::symlink(base.join("nowhere.a"), base.join("dangling-link").join(&filename))
            .expect("create dangling link entry");
        std::os::unix::fs::symlink(&target, base.join("link").join(&filename))
            .expect("create link entry");

        for case in cases {
            let directory = base.join(case);
            let archive = directory.join(&filename);
            let error = bridge
                .validate_override_archive(&filename, &directory)
                .expect_err("an invalid override entry must fail");
            let LinkError::MissingBridge { archive: reported, .. } = &error else {
                panic!("expected a missing-bridge error, got {error}");
            };
            assert_eq!(reported.as_deref(), Some(archive.display().to_string().as_str()), "{case}");
            let rendered = error.to_string();
            assert!(rendered.contains(&format!("needs: {}", archive.display())), "{case}:\n{rendered}");
            assert!(rendered.contains("Replace invalid archive"), "{case}:\n{rendered}");
            assert!(rendered.contains("unset ELEPHC_WEB_LIB_DIR"), "{case}:\n{rendered}");
            assert!(
                !rendered.contains(&format!("Put {filename} in")),
                "an existing entry must not be reported as missing, {case}:\n{rendered}"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Installs replacement search directories for the current test thread, clearing them on
    /// drop so a panicking test cannot leak them into the next test run on the same thread.
    struct TestArchiveSearchDirs;

    impl TestArchiveSearchDirs {
        /// Makes `archive_search_dirs()` answer `directories` until the guard is dropped.
        fn install(directories: Vec<PathBuf>) -> Self {
            elephc_codegen_support::linker::bridges::set_test_archive_search_dirs(Some(directories));
            Self
        }
    }

    impl Drop for TestArchiveSearchDirs {
        /// Restores the executable- and environment-derived search directories.
        fn drop(&mut self) {
            elephc_codegen_support::linker::bridges::set_test_archive_search_dirs(None);
        }
    }

    /// A dangling symbolic link where an archive belongs stops production discovery and is
    /// reported as an invalid file at that path, with the directories reached so far (#1420).
    ///
    /// `Path::exists()` follows the link and answers false for a dangling one, so discovery
    /// skipped it and linked the valid archive a later directory holds, never reaching
    /// `validate_archive`. This drives `archive_path()` itself, the entry point linking uses,
    /// so the search, the validation and the `looked in:` context all come from the same
    /// `archive_search_dirs()` list: the directories up to the match are listed, the one after
    /// it is not. The installed directories also set aside an inherited `ELEPHC_TLS_LIB_DIR`,
    /// so the test checks discovery whatever the developer's shell exports.
    #[test]
    fn dangling_archive_link_stops_production_discovery_with_its_search_context() {
        let bridge = bridge_for_library("elephc_tls").expect("tls bridge");
        let filename = bridge.archive_filename();
        let base = std::env::temp_dir().join(format!(
            "elephc-dangling-archive-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let directories: Vec<PathBuf> =
            ["first", "second", "third"].iter().map(|name| base.join(name)).collect();
        for directory in &directories {
            std::fs::create_dir_all(directory).expect("create search directory");
        }
        let dangling = directories[1].join(&filename);
        std::os::unix::fs::symlink(base.join("nowhere.a"), &dangling).expect("create dangling link");
        std::fs::write(directories[2].join(&filename), b"!<arch>\n").expect("create later archive");

        let error = {
            let _search = TestArchiveSearchDirs::install(directories.clone());
            assert_eq!(bridge.find_archive().as_deref(), Some(dangling.as_path()));
            bridge
                .archive_path()
                .expect_err("a dangling link must stop discovery, not fall through to a later archive")
        };
        let _ = std::fs::remove_dir_all(&base);

        let LinkError::MissingBridge { archive, searched, override_dir, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(archive.as_deref(), Some(dangling.display().to_string().as_str()));
        assert_eq!(
            searched,
            &directories[..=1]
                .iter()
                .map(|directory| directory.display().to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(override_dir, &None);
        let rendered = error.to_string();
        assert!(rendered.contains(&format!("needs: {}", dangling.display())), "{rendered}");
        for reached in &directories[..=1] {
            let line = format!("    {}", reached.display());
            assert!(rendered.lines().any(|rendered_line| rendered_line == line), "{rendered}");
        }
        let later = format!("    {}", directories[2].display());
        assert!(
            !rendered.lines().any(|rendered_line| rendered_line == later),
            "a directory after the match must not be listed as searched:\n{rendered}"
        );
        assert!(rendered.contains("Replace invalid archive"), "{rendered}");
        assert!(rendered.contains("ELEPHC_TLS_LIB_DIR"), "{rendered}");
    }

    /// The override error names the archive that was actually wanted.
    ///
    /// `ELEPHC_MAGICIAN_LIB_DIR` resolves TWO archives — the plain `libelephc_magician.a` and
    /// the curl-aware `libelephc_magician_curl.a`. Reporting the plain one for a missing
    /// curl-aware build sends someone looking for a file that is present and fine.
    #[test]
    fn invalid_override_message_names_the_curl_aware_archive_when_that_is_the_one_missing() {
        let bridge = bridge_for_library("elephc_magician").expect("magician bridge");
        let directory = std::env::temp_dir().join(format!(
            "elephc-override-curl-miss-{}",
            std::process::id()
        ));
        let rendered = bridge
            .validate_override_archive(&bridge.magician_curl_archive_filename(), &directory)
            .expect_err("an override directory without the archive must fail")
            .to_string();

        assert!(rendered.contains("needs: libelephc_magician_curl.a"));
        assert!(!rendered.contains("needs: libelephc_magician.a"));
    }

    /// An unknown named bridge has no archive or search metadata, so only its name is rendered.
    #[test]
    fn missing_bridge_outside_the_table_renders_only_its_name() {
        let error = LinkError::MissingBridge {
            name: "elephc_not_a_bridge".to_string(),
            archive: None,
            env_var: None,
            searched: Vec::new(),
            override_dir: None,
        };
        assert_eq!(
            error.to_string(),
            "required Elephc bridge `elephc_not_a_bridge` could not be found"
        );

        let path = std::env::temp_dir();
        let plan = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            &path,
            "elephc_not_a_bridge",
            false,
        )]);
        let rendered = resolve_with(&plan, &[], Platform::Linux, |_| {
            panic!("an exact path must not invoke discovery")
        })
        .expect_err("an unknown bridge with a missing exact archive must fail")
        .to_string();
        assert!(rendered.contains(&format!("needs: {}", path.display())));
        assert!(!rendered.contains("looked in:"));
    }

    /// Verifies exact bridge items reject empty files and symbolic links before rendering.
    #[test]
    fn exact_bridge_requires_nonempty_regular_nonsymlink_file() {
        let base = std::env::temp_dir().join(format!(
            "elephc-linker-bridge-validation-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&base).expect("create bridge validation fixture");
        let empty = base.join("empty.a");
        std::fs::write(&empty, b"").expect("create empty archive fixture");
        let empty_plan = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            &empty,
            "elephc_tls",
            false,
        )]);
        let invalid = resolve_with(&empty_plan, &[], Platform::Linux, |_| {
            panic!("exact path must not invoke locator")
        })
        .expect_err("empty exact-path archive must fail");
        assert!(invalid.to_string().contains(&empty.display().to_string()));
        assert!(!invalid.to_string().contains("looked in:"));

        let symlink = base.join("symlink.a");
        let _ = std::fs::remove_file(&symlink);
        std::os::unix::fs::symlink(std::env::current_exe().expect("test executable"), &symlink)
            .expect("create archive symlink fixture");
        let invalid = validate_archive_path("elephc_tls", symlink.clone())
            .expect_err("a symlink is not a regular archive")
            .to_string();
        assert!(invalid.contains(&symlink.display().to_string()));
        assert!(!invalid.contains("looked in:"));

        let _ = std::fs::remove_file(empty);
        let _ = std::fs::remove_file(symlink);
        let _ = std::fs::remove_dir(base);
    }

    /// `resolve()` only chooses the curl-aware `elephc_magician` locator when the SAME
    /// plan also names `elephc_curl` — an eval-only plan (no curl anywhere in it) must
    /// keep resolving the plain `libelephc_magician.a` slot, so a curl-free program never
    /// pays any curl-aware-build cost.
    #[test]
    fn plan_requires_library_finds_named_and_resolved_curl_bridge() {
        let magician_only = LinkPlan::from_items(vec![LinkItem::NamedLibrary {
            name: "elephc_magician".to_string(),
            origin: LinkOrigin::Runtime,
        }]);
        assert!(!plan_requires_library(&magician_only, "elephc_curl"));

        let both_named = LinkPlan::from_items(vec![
            LinkItem::NamedLibrary {
                name: "elephc_magician".to_string(),
                origin: LinkOrigin::Runtime,
            },
            LinkItem::NamedLibrary {
                name: "elephc_curl".to_string(),
                origin: LinkOrigin::Runtime,
            },
        ]);
        assert!(plan_requires_library(&both_named, "elephc_curl"));

        // A test harness that hands `resolve()` an already-located `StaticArchive` (rather
        // than a `NamedLibrary` still waiting on bridge resolution) must be recognized too.
        let already_resolved = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            PathBuf::from("/tmp/libelephc_curl.a"),
            "elephc_curl",
            true,
        )]);
        assert!(plan_requires_library(&already_resolved, "elephc_curl"));
    }

    /// The curl-aware magician archive is a DISTINCT filename from the plain one — this is
    /// the invariant `magician_curl_archive_path`'s doc comment depends on: the two builds
    /// must never share (and therefore never clobber) one file on disk.
    #[test]
    fn magician_curl_archive_filename_is_distinct_from_the_plain_one() {
        let magician = bridge_for_library("elephc_magician").expect("magician bridge");
        assert_eq!(magician.archive_filename(), "libelephc_magician.a");
        assert_eq!(
            magician.magician_curl_archive_filename(),
            "libelephc_magician_curl.a"
        );
        assert_ne!(
            magician.archive_filename(),
            magician.magician_curl_archive_filename()
        );
    }

    /// The exact routing decision `resolve()` makes (per-bridge, once per plan): the
    /// `elephc_magician` bridge resolves to a `_curl`-suffixed archive only when the SAME
    /// plan also names `elephc_curl`; every other bridge, and a magician-only plan, must
    /// keep resolving to the plain archive. Exercised through `resolve_with`'s injected
    /// locator (mirroring `resolve()`'s own closure shape exactly) with sentinel paths, so
    /// this needs no real bridge archives on disk — only `plan_requires_library`'s real
    /// (already separately tested) answer drives which branch each fake locator call
    /// takes.
    #[test]
    fn resolve_routes_magician_to_the_curl_aware_locator_only_when_the_plan_needs_curl() {
        /// Resolves a plan with sentinel archives while preserving the real routing decision.
        fn resolve_with_fake_locators(plan: &LinkPlan) -> BridgeResolution {
            let needs_curl = plan_requires_library(plan, "elephc_curl");
            resolve_with(plan, &[], Platform::Linux, |bridge| {
                if bridge.lib_name == "elephc_magician" && needs_curl {
                    Ok(PathBuf::from("/fake/libelephc_magician_curl.a"))
                } else {
                    Ok(PathBuf::from(format!("/fake/lib{}.a", bridge.lib_name)))
                }
            })
            .expect("fake locators never fail")
        }

        /// Extracts the resolved Magician archive path from a synthetic link plan.
        fn magician_archive_path(resolution: &BridgeResolution) -> PathBuf {
            resolution
                .plan
                .items()
                .iter()
                .find_map(|item| match item {
                    LinkItem::StaticArchive {
                        path,
                        origin: LinkOrigin::Bridge { name },
                        ..
                    } if name == "elephc_magician" => Some(path.clone()),
                    _ => None,
                })
                .expect("elephc_magician resolved to a static archive")
        }

        let magician_and_curl = LinkPlan::from_items(vec![
            LinkItem::NamedLibrary {
                name: "elephc_magician".to_string(),
                origin: LinkOrigin::Runtime,
            },
            LinkItem::NamedLibrary {
                name: "elephc_curl".to_string(),
                origin: LinkOrigin::Runtime,
            },
        ]);
        let resolution = resolve_with_fake_locators(&magician_and_curl);
        assert_eq!(
            magician_archive_path(&resolution),
            PathBuf::from("/fake/libelephc_magician_curl.a")
        );

        let magician_only = LinkPlan::from_items(vec![LinkItem::NamedLibrary {
            name: "elephc_magician".to_string(),
            origin: LinkOrigin::Runtime,
        }]);
        let resolution = resolve_with_fake_locators(&magician_only);
        assert_eq!(
            magician_archive_path(&resolution),
            PathBuf::from("/fake/libelephc_magician.a")
        );
    }

}

mod linker__linker__libsystem_stub {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    const UMBRELLA: &str = "--- !tapi-tbd\ntbd-version:     4\ntargets:         [ x86_64-macos, arm64e-macos ]\ninstall-name:    '/usr/lib/libSystem.B.dylib'\ncurrent-version: 1359.40.3\nreexported-libraries:\n  - targets:         [ x86_64-macos, arm64e-macos ]\n    libraries:       [ '/usr/lib/system/libfoo.dylib' ]\nexports:\n  - targets:         [ x86_64-macos ]\n    symbols:         [ _x86_only ]\n  - targets:         [ arm64e-macos ]\n    symbols:         [ _umbrella,\n                       '_quoted' ]\n--- !tapi-tbd\ntbd-version:     4\ntargets:         [ arm64e-macos ]\ninstall-name:    '/usr/lib/system/libfoo.dylib'\nparent-umbrella:\n  - targets:         [ arm64e-macos ]\n    umbrella:        System\nexports:\n  - targets:         [ arm64e-macos ]\n    symbols:         [ _foo ]\n    weak-symbols:    [ _weakfoo ]\n    thread-local-symbols: [ _tlsfoo ]\n...\n";

    /// The flat stub holds arm64 symbols of the umbrella and its re-exports, by kind, and drops others.
    #[test]
    fn flatten_unions_arm64_exports_across_reexported_libraries() {
        let docs = parse_tbd(UMBRELLA).unwrap();
        let stub = flatten(&docs, "/usr/lib/libSystem.B.dylib", "27.2").unwrap();
        for wanted in ["'_umbrella'", "'_quoted'", "'_foo'", "'_weakfoo'", "'_tlsfoo'", "weak-symbols:", "thread-local-symbols:"] {
            assert!(stub.contains(wanted), "{wanted} missing from:\n{stub}");
        }
        assert!(!stub.contains("_x86_only"));
        assert!(stub.contains("install-name:    '/usr/lib/libSystem.B.dylib'"));
        assert!(stub.contains("current-version: 1359.40.3"));
    }

    /// An unreadable or unsupported tbd is an error (the caller then links the real SDK).
    #[test]
    fn unsupported_tbd_input_is_an_error() {
        assert!(parse_tbd(&UMBRELLA.replace("tbd-version:     4", "tbd-version:     3")).is_err());
        let block = UMBRELLA.replace("symbols:         [ _foo ]", "symbols:\n      - _foo");
        assert!(parse_tbd(&block).is_err());
        let missing = UMBRELLA.replace("/usr/lib/system/libfoo.dylib' ]\nexports", "/usr/lib/system/libbar.dylib' ]\nexports");
        let docs = parse_tbd(&missing).unwrap();
        assert!(flatten(&docs, "/usr/lib/libSystem.B.dylib", "27.2").is_err());
        let result = stub_root("/nonexistent/elephc/MacOSX.sdk", "27.2", "27.2");
        assert!(result.is_err());
    }

    /// `$ld$` directives for old OSes are dropped; ones that may apply to the target refuse the stub.
    #[test]
    fn ld_directives_are_dropped_for_old_os_and_refused_otherwise() {
        let old = UMBRELLA.replace("_foo ]", "_foo, '$ld$add$os10.12$_old' ]");
        let stub = flatten(&parse_tbd(&old).unwrap(), "/usr/lib/libSystem.B.dylib", "27.2").unwrap();
        assert!(!stub.contains("$ld$"));
        let new = UMBRELLA.replace("_foo ]", "_foo, '$ld$hide$os27.2$_x' ]");
        assert!(flatten(&parse_tbd(&new).unwrap(), "/usr/lib/libSystem.B.dylib", "27.2").is_err());
        let unversioned = UMBRELLA.replace("_foo ]", "_foo, '$ld$previous$/usr/lib/x.dylib$$1$3.0$5.0$_y' ]");
        assert!(flatten(&parse_tbd(&unversioned).unwrap(), "/usr/lib/libSystem.B.dylib", "27.2").is_err());
    }

    /// The cache key changes with the SDK path, version, and the tbd's size or mtime.
    #[test]
    fn cache_key_changes_with_the_sdk() {
        let base = cache_key("/sdk/A.sdk", "27.2", 100, 5);
        assert_eq!(base, cache_key("/sdk/A.sdk", "27.2", 100, 5));
        for other in [
            cache_key("/sdk/B.sdk", "27.2", 100, 5),
            cache_key("/sdk/A.sdk", "27.3", 100, 5),
            cache_key("/sdk/A.sdk", "27.2", 101, 5),
            cache_key("/sdk/A.sdk", "27.2", 100, 6),
        ] {
            assert_ne!(base, other);
        }
    }

    /// Stub eligibility: archives and search paths are fine, other libraries and frameworks are not.
    #[test]
    fn plan_allows_stub_only_without_sdk_libraries_or_frameworks() {
        let mut plan = LinkPlan::new();
        plan.push(LinkItem::SearchPath(PathBuf::from("/x")));
        assert!(plan_allows_stub(&plan));
        plan.push(LinkItem::Framework("CoreFoundation".into()));
        assert!(!plan_allows_stub(&plan));
        let mut named = LinkPlan::new();
        named.push(LinkItem::named_user("iconv"));
        assert!(!plan_allows_stub(&named));
    }

    /// Builds a minimal 64-bit Mach-O image with an `LC_UUID` and an `LC_CODE_SIGNATURE`.
    fn image(uuid: u8, signature: u8, body: u8) -> Vec<u8> {
        let mut bytes = vec![0u8; 32 + 24 + 16 + 8 + 8];
        bytes[0..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&2u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&40u32.to_le_bytes());
        bytes[32..36].copy_from_slice(&0x1b_u32.to_le_bytes());
        bytes[36..40].copy_from_slice(&24u32.to_le_bytes());
        bytes[40..56].fill(uuid);
        bytes[56..60].copy_from_slice(&0x1d_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&16u32.to_le_bytes());
        bytes[64..68].copy_from_slice(&80u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&8u32.to_le_bytes());
        bytes[72..80].fill(body);
        bytes[80..88].fill(signature);
        bytes
    }

    /// Verification ignores UUID and signature bytes only.
    #[test]
    fn images_match_ignores_only_uuid_and_signature() {
        assert!(images_match(&image(1, 2, 3), &image(9, 8, 3)).is_ok());
        assert!(images_match(&image(1, 2, 3), &image(1, 2, 4)).is_err());
        assert!(images_match(b"not macho", &image(1, 2, 3)).is_err());
    }

    /// Creates a fresh scratch directory holding a fake SDK whose `libSystem.tbd` is `UMBRELLA`.
    fn scratch_with_fake_sdk(tag: &str) -> (PathBuf, PathBuf) {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let scratch = std::env::temp_dir().join(format!("elephc-stub-test-{tag}-{}-{nanos}", std::process::id()));
        let sdk = scratch.join("fake.sdk");
        std::fs::create_dir_all(sdk.join("usr/lib")).unwrap();
        std::fs::write(sdk.join("usr/lib/libSystem.tbd"), UMBRELLA).unwrap();
        (scratch, sdk)
    }

    /// A group/world-writable cache base is restricted to 0700 before a stub is published, and
    /// again before an already published stub is trusted (the early-return path).
    #[test]
    fn stub_cache_base_is_hardened_before_publishing_and_before_trusting() {
        use std::os::unix::fs::PermissionsExt;
        let (scratch, sdk) = scratch_with_fake_sdk("harden");
        let base = scratch.join("base");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let sdk_path = sdk.to_str().unwrap();
        let unused_fallback = scratch.join("fallback");
        let root = stub_root_in(base.clone(), unused_fallback.clone(), sdk_path, "27.2", "27.2").unwrap();
        assert_eq!(mode(&base), 0o700);
        assert!(root.starts_with(base.join("libsystem-stub")));
        assert!(root.join("usr/lib/libSystem.tbd").is_file());
        // The stub now exists: loosening the base again must be undone before it is trusted.
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
        let again = stub_root_in(base.clone(), unused_fallback, sdk_path, "27.2", "27.2").unwrap();
        assert_eq!(again, root);
        assert_eq!(mode(&base), 0o700);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// When neither the requested directory nor the fallback can be used the stub is refused, so
    /// `link_with_stub` takes its `Err` branch and links the real SDK.
    #[test]
    fn unusable_cache_directories_refuse_the_stub() {
        let (scratch, sdk) = scratch_with_fake_sdk("unusable");
        let file = scratch.join("regular-file");
        std::fs::write(&file, b"x").unwrap();
        let result = stub_root_in(file.clone(), file.join("fallback"), sdk.to_str().unwrap(), "27.2", "27.2");
        assert!(result.is_err(), "{result:?}");
        assert!(!scratch.join("libsystem-stub").exists());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// The verification probe is linked in a fresh owner-only directory that is neither beside
    /// the output nor named after the process id, and keeps the output's file name.
    #[test]
    fn verify_probe_uses_a_private_directory_and_keeps_the_output_name() {
        use std::os::unix::fs::PermissionsExt;
        let out = Path::new("/tmp/elephc-verify-output-dir/app");
        let (first_dir, first) = verify_probe_path(out).unwrap();
        let (second_dir, second) = verify_probe_path(out).unwrap();
        assert_eq!(first.file_name(), out.file_name());
        assert_eq!(first.parent(), Some(first_dir.as_path()));
        assert_ne!(first_dir, second_dir, "every probe gets its own directory");
        assert_ne!(first_dir.parent(), out.parent(), "the probe directory is not beside the output");
        assert!(!first_dir.to_string_lossy().ends_with(&std::process::id().to_string()));
        let mode = std::fs::metadata(&first_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!first.exists() && !second.exists());
        let _ = std::fs::remove_dir(&first_dir);
        let _ = std::fs::remove_dir(&second_dir);
    }

    /// With the stub declined the real SDK is linked; a failing stub link falls back to it.
    #[test]
    fn fallback_links_the_real_sdk_and_reports_its_output() {
        use std::os::unix::process::ExitStatusExt;
        let ok = |code: i32| Output { status: std::process::ExitStatus::from_raw(code << 8), stdout: vec![], stderr: b"boom".to_vec() };
        let seen = std::cell::RefCell::new(Vec::new());
        let run = |root: &OsStr, _out: &Path| -> std::io::Result<Output> {
            seen.borrow_mut().push(root.to_string_lossy().into_owned());
            Ok(ok(if root == OsStr::new("/real.sdk") { 0 } else { 1 }))
        };
        let out = Path::new("/tmp/elephc-never-written");
        let declined = link_with_stub(StubMode::Auto, false, "/real.sdk", "27.2", out, &run).unwrap();
        assert!(declined.status.success());
        let forced = link_with_stub(StubMode::Sdk, true, "/real.sdk", "27.2", out, &run).unwrap();
        assert!(forced.status.success());
        assert_eq!(*seen.borrow(), ["/real.sdk", "/real.sdk"]);
        // An SDK without a readable tbd cannot produce a stub: the real SDK is linked.
        let unreadable = link_with_stub(StubMode::Auto, true, "/real.sdk", "27.2", out, &run).unwrap();
        assert!(unreadable.status.success());
        assert_eq!(seen.borrow().last().unwrap(), "/real.sdk");
    }

}

mod linker__linker__chunked_assembly {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// Only ELF targets use partitioning, with the exact same size threshold on both CPUs.
    #[test]
    fn chunked_assembly_target_matrix() {
        for name in ["linux-x86_64", "linux-aarch64", "macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            let target = Target::parse(name).unwrap();
            assert!(!should_chunk(target, LARGE_ASSEMBLY_BYTES - 1));
            assert_eq!(should_chunk(target, LARGE_ASSEMBLY_BYTES), name.starts_with("linux-"));
        }
    }

    /// String payloads, escaped quotes and comments do not invent cross-input references.
    #[test]
    fn chunked_assembly_local_token_boundaries() {
        let mut symbols = Vec::new();
        symbol_tokens(".quad .Lreal, prefix.Lnot, .Lother # .Lcomment", Arch::X86_64, |s| if s.starts_with(".L") { symbols.push(s.to_owned()); });
        symbol_tokens(r#".ascii ".Lstring\".Lquoted" // .Lcomment"#, Arch::AArch64, |s| if s.starts_with(".L") { symbols.push(s.to_owned()); });
        symbol_tokens("add x0, x0, #:lo12:.Larm // .Lcomment", Arch::AArch64, |s| if s.starts_with(".L") { symbols.push(s.to_owned()); });
        assert_eq!(symbols, [".Lreal", ".Lother", ".Larm"]);
    }

    /// While the library API collects output, a tool that succeeds keeps its text as a warning
    /// line, and a tool that fails returns its text in the error instead of a line.
    #[cfg(unix)]
    #[test]
    fn collected_tool_output_is_a_warning_on_success_and_the_error_on_failure() {
        use elephc_core::errors::sink::{begin_collecting, Collected, LineSeverity};

        let guard = begin_collecting();
        run("Assembler", Command::new("sh").args(["-c", "echo note >&2"])).expect("the tool succeeds");
        let failure = run("Assembler", Command::new("sh").args(["-c", "echo bad >&2; exit 3"]))
            .expect_err("the tool fails");
        let collected = guard.take();
        drop(guard);

        assert!(failure.starts_with("bad\nAssembler failed with "), "{failure}");
        assert_eq!(collected.len(), 1, "{collected:?}");
        assert!(
            matches!(&collected[0], Collected::Line { severity: LineSeverity::Warning, text } if text == "note"),
            "{collected:?}"
        );
    }

    /// Separate function inputs retain local-label addresses and their original data bytes.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn chunked_assembly_links_cross_section_locals_and_cleans_staging() {
        let owner = Staging::create(Path::new("test.o")).unwrap();
        let source = owner.0.join("source.s");
        fs::write(&source, concat!(
            ".intel_syntax noprefix\n.section .text.main,\"ax\",@progbits\n.globl main\nmain:\n",
            "push rbx\nlea rdi, [rip + message]\ncall puts\ncall qword ptr [rip + pointer]\nmov ebx, eax\n",
            "call qword ptr [rip + named_pointer]\nadd eax, ebx\npop rbx\nret\n",
            ".data\npointer: .quad .Lanswer\nnamed_pointer: .quad named_answer\n",
            "answer_number: .long 17\nmessage: .asciz \"chunked\"\n.ascii \".Lstring\"\n",
            ".section .text.answer,\"ax\",@progbits\n.Lanswer:\nmov eax, 20\nret\n",
            ".section .text.named_answer,\"ax\",@progbits\nnamed_answer:\nmov eax, dword ptr [rip + answer_number]\nret\n",
            ".section .note.GNU-stack,\"\",@progbits\n",
        )).unwrap();
        let target = Target::parse("linux-x86_64").unwrap();
        let object = owner.0.join("program.o");
        assemble_partitioned(target, &source, &object, 1).unwrap();
        let executable = owner.0.join("program");
        run("test linker", Command::new("gcc").arg("-no-pie").arg(&object).arg("-o").arg(&executable)).unwrap();
        let result = Command::new(executable).output().unwrap();
        assert_eq!(result.status.code(), Some(37));
        assert_eq!(result.stdout, b"chunked\n");
        let table = Command::new("readelf").arg("-Ws").arg(&object).output().unwrap();
        let table = String::from_utf8(table.stdout).unwrap();
        assert!(table.lines().any(|line| line.ends_with(" main") && line.contains("GLOBAL DEFAULT")));
        assert!(table.lines().any(|line| line.ends_with(" named_answer") && line.contains("GLOBAL HIDDEN")));
        assert_eq!(fs::read_dir(&owner.0).unwrap().count(), 3);
        let object_bytes = fs::read(object).unwrap();
        assert!(object_bytes.windows(8).any(|window| window == b".Lstring"));
    }

    /// Tool failures keep diagnostics and remove every newly owned intermediate input.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn chunked_assembly_failure_cleans_staging() {
        let owner = Staging::create(Path::new("test.o")).unwrap();
        let source = owner.0.join("bad.s");
        fs::write(&source, ".section .text.bad,\"ax\",@progbits\nthis_is_not_an_instruction\n").unwrap();
        let output = owner.0.join("bad.o");
        assert!(assemble_partitioned(Target::parse("linux-x86_64").unwrap(), &source, &output, 1).is_err());
        assert!(!output.exists());
        assert_eq!(fs::read_dir(&owner.0).unwrap().count(), 1);
    }

}

mod linker__linker__locator {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// The locator is per thread: a value installed on one thread is not seen by another.
    #[test]
    fn locators_are_per_thread() {
        set_active(BridgeLocator::Unavailable);
        let other = std::thread::spawn(active).join().expect("thread finishes");
        assert_eq!(other, BridgeLocator::Discover);
        assert_eq!(active(), BridgeLocator::Unavailable);
        set_active(BridgeLocator::Discover);
    }

    /// A source tree's bridge archives are looked for where a library compilation builds them,
    /// then in the tree's debug and release output.
    #[test]
    fn source_tree_output_is_the_library_build_then_debug_then_release() {
        let tree = Path::new("/src/elephc");
        let dirs = source_tree_output_dirs(tree);
        assert_eq!(dirs.len(), 3);
        assert!(dirs[0].starts_with(library_bridge_target_dir(tree)) && dirs[0].ends_with("debug"));
        assert!(!dirs[1].starts_with(library_bridge_target_dir(tree)) && dirs[1].ends_with("debug"));
        assert!(dirs[2].ends_with("release"));
    }

    /// The lookup follows the directories the inherited `cargo build` writes: under the
    /// target directory it names, and under the build target's triple when one is set.
    #[test]
    fn source_tree_output_follows_the_cargo_environment() {
        use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
        let tree = Path::new("/src/elephc");
        assert_eq!(
            source_tree_output_dirs_with(tree, None, None),
            vec![tree.join("target/debug"), tree.join("target/release")]
        );
        assert_eq!(
            source_tree_output_dirs_with(tree, Some(OsStr::new("out")), Some(OsStr::new("x86_64-unknown-linux-gnu"))),
            vec![
                tree.join("out/x86_64-unknown-linux-gnu/debug"),
                tree.join("out/x86_64-unknown-linux-gnu/release"),
            ]
        );
    }

}

mod linker__linker__archive_dedup {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// While the library API collects output, an archive tool's text is a warning line,
    /// whether the tool succeeded or failed, and its status is still reported.
    #[cfg(unix)]
    #[test]
    fn collected_archive_tool_output_is_a_warning() {
        use elephc_core::errors::sink::{begin_collecting, Collected, LineSeverity};

        let guard = begin_collecting();
        assert_eq!(run_archive_tool(Command::new("sh").args(["-c", "echo kept >&2"])), Some(true));
        assert_eq!(run_archive_tool(Command::new("sh").args(["-c", "echo refused >&2; exit 1"])), Some(false));
        let collected = guard.take();
        drop(guard);

        let lines: Vec<&str> = collected
            .iter()
            .filter_map(|item| match item {
                Collected::Line { severity: LineSeverity::Warning, text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(lines, ["kept", "refused"], "{collected:?}");
    }

    /// Issue #889: the scratch directory is unpredictable, owner-only, and freshly created.
    ///
    /// The old path was `<tmp>/elephc-link-dedup-<pid>` created with `create_dir_all`, which
    /// succeeds on a directory that already exists — so another local user could pre-create
    /// it with permissive access and plant symlinks inside.
    #[test]
    fn scratch_is_unpredictable_private_and_fresh() {
        use std::os::unix::fs::PermissionsExt;

        let first = create_private_scratch().expect("scratch must be creatable");
        let second = create_private_scratch().expect("scratch must be creatable");

        assert_ne!(first, second, "two scratch paths must not collide");
        assert!(
            !first.to_string_lossy().contains(&std::process::id().to_string()),
            "the name must not be derived from the pid: {first:?}"
        );

        for path in [&first, &second] {
            let metadata = std::fs::metadata(path).expect("scratch must exist");
            assert!(metadata.is_dir());
            assert_eq!(
                metadata.permissions().mode() & 0o777,
                0o700,
                "scratch must be owner-only: {path:?}"
            );
            assert_eq!(
                std::fs::read_dir(path).expect("scratch must be readable").count(),
                0,
                "scratch must be fresh and empty: {path:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
    }

    /// A destination that already exists — a planted symlink among them — is REFUSED rather
    /// than followed and truncated.
    #[test]
    fn an_existing_destination_is_refused_not_followed() {
        let scratch = create_private_scratch().expect("scratch must be creatable");
        let victim = scratch.join("victim.txt");
        std::fs::write(&victim, b"original").expect("victim must be writable");

        let planted = scratch.join("libbridge.a");
        std::os::unix::fs::symlink(&victim, &planted).expect("symlink must be creatable");

        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&planted);
        assert!(
            opened.is_err(),
            "create_new must refuse a pre-existing destination"
        );
        assert_eq!(
            std::fs::read(&victim).expect("victim must still be readable"),
            b"original",
            "the symlink target must be untouched"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

}

mod linker__linker__sdk {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// The version comes from the SDK settings file's `Version` key.
    #[test]
    fn sdk_settings_version_is_read_from_the_version_key() {
        let text = r#"{"DisplayName":"macOS 27.2","Version":"27.2","CanonicalName":"macosx27.2"}"#;
        assert_eq!(parse_sdk_settings_version(text).as_deref(), Some("27.2"));
        assert_eq!(parse_sdk_settings_version(r#"{"Version":""}"#), None);
        assert_eq!(parse_sdk_settings_version(r#"{"DisplayName":"x"}"#), None);
        assert_eq!(parse_sdk_settings_version("not json"), None);
    }

    /// A missing settings file yields `None` so the caller falls back to `xcrun`.
    #[test]
    fn missing_sdk_settings_file_has_no_version() {
        assert_eq!(sdk_settings_version("/nonexistent/elephc/MacOSX.sdk"), None);
    }

    /// The Command Line Tools and Xcode SDK layouts map to their toolchain linkers.
    #[test]
    fn direct_linker_candidates_cover_clt_and_xcode_layouts() {
        let clt = direct_linker_candidates("/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk");
        assert_eq!(
            clt.last().unwrap().to_str().unwrap(),
            "/Library/Developer/CommandLineTools/usr/bin/ld"
        );
        let xcode = direct_linker_candidates(
            "/Applications/Xcode.app/Contents/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk",
        );
        assert_eq!(
            xcode.first().unwrap().to_str().unwrap(),
            "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/ld"
        );
        assert!(direct_linker_candidates("/somewhere/else").is_empty());
    }

    /// Verifies an empty SDK result yields an actionable Xcode tools hint.
    #[test]
    fn empty_sdk_path_produces_actionable_error() {
        let error = validate_macos_sdk_path("macosx", "   ").expect_err("empty path must fail");
        assert!(error.contains("xcode-select --install"), "got: {error}");
    }

    /// Verifies a valid SDK path is trimmed but otherwise unchanged.
    #[test]
    fn valid_sdk_path_is_returned_trimmed() {
        let path = validate_macos_sdk_path("macosx", "  /Library/Dev/MacOSX.sdk\n")
            .expect("valid SDK path");
        assert_eq!(path, "/Library/Dev/MacOSX.sdk");
    }

    /// A missing iOS SDK must not recommend `xcode-select --install`: the
    /// Command Line Tools it installs ship no iOS SDK, so that advice loops.
    #[test]
    fn missing_ios_sdk_points_at_full_xcode_not_the_command_line_tools() {
        let error = validate_macos_sdk_path("iphonesimulator", "").expect_err("empty path fails");
        assert!(error.contains("iphonesimulator"), "must name the SDK: {error}");
        assert!(error.contains("full Xcode"), "must point at Xcode: {error}");
        assert!(
            !error.contains("xcode-select --install"),
            "the CLT hint is wrong for iOS SDKs: {error}"
        );
    }

}

mod linker__linker__native_packages {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// Every entry names a bridge the linker table knows, so a rename cannot orphan it.
    #[test]
    fn native_package_bridges_exist_in_the_bridge_table() {
        for (bridge, packages) in BRIDGE_NATIVE_PACKAGES {
            assert!(
                crate::linker::bridges::BRIDGES
                    .iter()
                    .any(|known| known.lib_name == *bridge),
                "{bridge} is not in BRIDGES"
            );
            assert!(!packages.is_empty(), "{bridge} lists no native package");
        }
    }

    /// Every listed package is a managed catalog package `elephc native add` accepts.
    #[test]
    fn native_packages_are_catalog_packages() {
        for (_, packages) in BRIDGE_NATIVE_PACKAGES {
            for package in *packages {
                assert!(
                    elephc_core::native_deps::packages()
                        .iter()
                        .any(|known| known.name == *package),
                    "{package} is not in the native catalog"
                );
            }
        }
    }

    /// Packages follow table order, not planning order, and appear once.
    #[test]
    fn native_packages_keep_link_order_without_duplicates() {
        let planned = ["elephc_openssl", "elephc_tls", "elephc_curl", "elephc_curl"]
            .map(String::from);
        assert_eq!(
            native_packages_for_libraries(&planned),
            ["curl", "openssl-crypto"]
        );
        assert!(native_packages_for_libraries(&["elephc_tls".to_string()]).is_empty());
    }

    /// A bridge without a native package reports none; one with a package reports it.
    #[test]
    fn native_packages_for_one_bridge() {
        let one = |library: &str| native_packages_for_libraries(&[library.to_string()]);
        assert_eq!(one("elephc_gmp"), ["gmp"]);
        assert!(one("elephc_tls").is_empty());
        assert!(one("not_a_bridge").is_empty());
    }

}

mod linker__linker__pdo {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::*;

    /// Verifies the selected feature list never repeats a Cargo feature.
    #[test]
    fn selected_cargo_features_are_unique() {
        let features = cargo_features();
        let unique = features.iter().copied().collect::<std::collections::HashSet<_>>();
        assert_eq!(features.len(), unique.len());
    }

}

mod linker__linker__command {

    use std::path::{Path, PathBuf};

    use elephc_core::platform::{AppleVariant, Arch, Platform, Target};
    use elephc_core::emit::Emit;
    use std::ffi::{OsStr, OsString};
    use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
    use crate::linker::command::{render_link_command, LinkPaths, RenderedCommand, MacSdk, LINUX_HARDENING_FLAGS, execute_tool};
use std::process::Command;

    use crate::linker::*;

    /// Returns fixed paths used by pure renderer tests.
    fn paths() -> LinkPaths<'static> {
        LinkPaths {
            bin: Path::new("out"),
            object: Path::new("user.o"),
            runtime: Path::new("runtime.o"),
        }
    }

    /// Renders one Linux executable command with no host probes.
    fn render_linux(plan: &LinkPlan) -> Vec<String> {
        render_link_command(
            Target::new(Platform::Linux, Arch::X86_64),
            Emit::Executable,
            paths(),
            plan,
            false,
            None,
            &[],
        )
        .arguments_lossy()
    }

    /// Renders one Linux shared-library command with no host probes.
    fn render_linux_cdylib(plan: &LinkPlan) -> Vec<String> {
        render_link_command(
            Target::new(Platform::Linux, Arch::X86_64),
            Emit::Cdylib,
            paths(),
            plan,
            false,
            None,
            &[],
        )
        .arguments_lossy()
    }

    /// Verifies a Linux shared library is section-collected like an executable.
    ///
    /// The flag is only meaningful because every symbol outside the export allowlist is already
    /// marked `.hidden`: without that, each `.globl __rt_*` would be an export, therefore a
    /// dynsym root, and the collector would have nothing to drop. A regression removing either
    /// half leaves a shared library carrying the whole runtime while still linking and passing
    /// its behaviour tests, which is why the flag is asserted rather than left to review.
    #[test]
    fn linux_shared_library_collects_unreachable_sections() {
        let args = render_linux_cdylib(&LinkPlan::new());
        assert!(args.iter().any(|arg| arg == "-shared"));
        assert!(
            args.iter().any(|arg| arg == "-Wl,--gc-sections"),
            "a shared library must collect unreachable sections: {args:?}"
        );
    }

    /// Verifies the executable path did not lose its collection flag while the cdylib gained one.
    #[test]
    fn linux_executable_still_collects_unreachable_sections() {
        let args = render_linux(&LinkPlan::new());
        assert!(args.iter().any(|arg| arg == "-Wl,--gc-sections"));
    }

    /// Renders one macOS executable command with injected SDK and Homebrew paths.
    fn render_macos(plan: &LinkPlan) -> Vec<String> {
        render_link_command(
            Target::new(Platform::MacOS, Arch::AArch64),
            Emit::Executable,
            paths(),
            plan,
            false,
            Some(MacSdk {
                path: "/SDK",
                version: "15.0",
            }),
            &["/brew/lib"],
        )
        .arguments_lossy()
    }

    /// A program that needs no bridge links exactly two objects and libSystem: no archive, no
    /// forced load, no search path, and swapping in a resolved linker path keeps every argument.
    #[test]
    fn macos_link_without_bridges_has_no_archive_and_keeps_args_under_a_resolved_linker() {
        let mut rendered = render_link_command(
            Target::new(Platform::MacOS, Arch::AArch64),
            Emit::Executable,
            paths(),
            &LinkPlan::new(),
            false,
            Some(MacSdk { path: "/SDK", version: "15.0" }),
            &[],
        );
        assert_eq!(rendered.program, OsString::from("ld"));
        let before = rendered.arguments_lossy();
        assert!(!before.iter().any(|arg| arg == "-force_load" || arg.ends_with(".a")));
        assert!(!before.iter().any(|arg| arg.starts_with("-L")));
        assert_eq!(before.last().map(String::as_str), Some("-lSystem"));
        rendered.use_program("/Library/Developer/CommandLineTools/usr/bin/ld");
        assert_eq!(rendered.arguments_lossy(), before);
        assert_eq!(
            rendered.program,
            OsString::from("/Library/Developer/CommandLineTools/usr/bin/ld")
        );
    }

    /// The link line with the stub differs from the real-SDK line only in the SDK root (and the
    /// output path when verifying); every other argument, including `-lSystem`, is unchanged.
    #[test]
    fn stub_link_line_differs_only_in_syslibroot_and_output() {
        let rendered = render_link_command(
            Target::new(Platform::MacOS, Arch::AArch64),
            Emit::Executable,
            paths(),
            &LinkPlan::new(),
            false,
            Some(MacSdk { path: "/SDK", version: "15.0" }),
            &[],
        );
        let real = rendered.arguments_lossy();
        let stub = rendered
            .with_syslibroot_and_output(OsStr::new("/cache/stub"), Path::new("/tmp/probe/out"))
            .arguments_lossy();
        assert_eq!(real.len(), stub.len());
        let changed: Vec<_> = real.iter().zip(&stub).filter(|(a, b)| a != b).collect();
        assert_eq!(changed.len(), 2, "{changed:?}");
        let position = stub.iter().position(|arg| arg == "-syslibroot").unwrap();
        assert_eq!(stub[position + 1], "/cache/stub");
        assert_eq!(real[position + 1], "/SDK");
        assert_eq!(stub.last().map(String::as_str), Some("-lSystem"));
    }

    /// Verifies iOS device and simulator links carry distinct platform tokens
    /// while sharing the compiler's fixed deployment floor.
    #[test]
    fn ios_link_commands_record_variant_and_deployment_floor() {
        for (variant, platform_name) in [
            (AppleVariant::IOS, "ios"),
            (AppleVariant::IOSSimulator, "ios-simulator"),
        ] {
            let args = render_link_command(
                Target::new_apple(Arch::AArch64, variant),
                Emit::Executable,
                paths(),
                &LinkPlan::new(),
                false,
                Some(MacSdk {
                    path: "/SDK",
                    version: "18.2",
                }),
                &[],
            )
            .arguments_lossy();
            let flag = args
                .iter()
                .position(|argument| argument == "-platform_version")
                .expect("Apple link must carry -platform_version");
            assert_eq!(args[flag + 1], platform_name);
            assert_eq!(args[flag + 2], elephc_core::platform::APPLE_IOS_MIN_OS);
            assert_eq!(args[flag + 3], "18.2");
        }
    }

    /// Verifies exact managed archives keep static mode and catalog order on both Linux architectures.
    #[test]
    fn linux_exact_archives_keep_static_and_order_on_both_architectures() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::managed_archive("shim.a", "pcre2"),
            LinkItem::managed_archive("posix.a", "pcre2"),
            LinkItem::managed_archive("pcre2.a", "pcre2"),
        ]);
        let commands = [
            render_linux(&plan),
            render_link_command(
                Target::new(Platform::Linux, Arch::AArch64),
                Emit::Executable,
                paths(),
                &plan,
                false,
                None,
                &[],
            )
            .arguments_lossy(),
        ];

        for args in commands {
            assert!(args.contains(&"-static".to_string()));
            let shim = args.iter().position(|argument| argument == "shim.a").unwrap();
            let posix = args.iter().position(|argument| argument == "posix.a").unwrap();
            let pcre2 = args.iter().position(|argument| argument == "pcre2.a").unwrap();
            assert!(shim < posix && posix < pcre2);
        }
    }

    /// Verifies a named user library selects the dynamic Linux rendering path.
    #[test]
    fn linux_named_library_omits_static() {
        let args = render_linux(&LinkPlan::from_items(vec![LinkItem::named_user(
            "sqlite3",
        )]));
        assert!(!args.contains(&"-static".to_string()));
        assert!(args.contains(&"-lsqlite3".to_string()));
    }

    /// Verifies Linux whole-archive markers surround only their bridge archive.
    #[test]
    fn linux_whole_archive_markers_are_bounded() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::bridge_archive("tls.a", "elephc_tls", true),
            LinkItem::managed_archive("pcre2.a", "pcre2"),
        ]);
        let args = render_linux(&plan);
        let open = args
            .iter()
            .position(|argument| argument == "-Wl,--whole-archive")
            .unwrap();
        let archive = args.iter().position(|argument| argument == "tls.a").unwrap();
        let close = args
            .iter()
            .position(|argument| argument == "-Wl,--no-whole-archive")
            .unwrap();
        let managed = args
            .iter()
            .position(|argument| argument == "pcre2.a")
            .unwrap();
        assert_eq!((archive, close), (open + 1, open + 2));
        assert!(close < managed);
    }

    /// Verifies two bridge archives enable `--allow-multiple-definition` even
    /// without whole-archiving: every Rust staticlib duplicates the allocator
    /// shims and shared dependency rcgu objects, so an auto-detected
    /// multi-bridge link (e.g. PDO's pdo+tls+phar+crypto plan) collides on GNU
    /// ld exactly like a forced whole-archive pair.
    #[test]
    fn linux_two_bridge_archives_allow_multiple_definition() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::bridge_archive("pdo.a", "elephc_pdo", false),
            LinkItem::bridge_archive("tls.a", "elephc_tls", false),
        ]);
        let args = render_linux(&plan);
        assert!(args.iter().any(|argument| argument == "-Wl,--allow-multiple-definition"));
    }

    /// Verifies the hosted-extension engine counts as a Rust bridge when the link plan is built
    /// the way the compiler builds it: the engine archive enters as a managed package (so it can
    /// follow the extension archives), and one more bridge such as `--with-crypto` then makes two
    /// Rust staticlibs, whose duplicate runtime members GNU ld refuses without the flag.
    #[test]
    fn linux_hosted_engine_plus_one_bridge_allows_multiple_definition() {
        use crate::link_planning::{build, LinkPlanningInputs, HOSTED_ENGINE_PACKAGE};
        use elephc_core::native_deps::ResolvedNativePackage;
use crate::link_plan::{LinkItem, LinkOrigin};

        let package = |name: &str, archive: &str| ResolvedNativePackage {
            package: name.to_string(),
            artifact_root: PathBuf::from("/cache"),
            archives: vec![PathBuf::from(archive)],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let packages = [
            package("extension:demo", "/cache/libdemo.a"),
            package(HOSTED_ENGINE_PACKAGE, "/cache/libelephc_zend.a"),
        ];
        let forced = ["elephc_crypto".to_string()];
        let planned = build(LinkPlanningInputs {
            user_libraries: &[],
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &[],
            runtime_requirements: &[],
            managed_packages: &packages,
            forced_bridges: &forced,
            web: false,
        });
        // Bridge resolution turns each named bridge into its archive.
        let resolved = LinkPlan::from_items(
            planned
                .items()
                .iter()
                .map(|item| match item {
                    LinkItem::NamedLibrary { name, origin: LinkOrigin::Bridge { .. } } => {
                        LinkItem::bridge_archive(format!("lib{name}.a"), name.clone(), false)
                    }
                    other => other.clone(),
                })
                .collect(),
        );
        let args = render_linux(&resolved);
        assert!(args.iter().any(|argument| argument == "-Wl,--allow-multiple-definition"), "{args:?}");
        let position = |needle: &str| args.iter().position(|argument| argument.ends_with(needle));
        assert!(position("libdemo.a") < position("libelephc_zend.a"), "the engine follows the extension: {args:?}");
    }

    /// Verifies a single bridge archive does not relax linker duplicate checks.
    #[test]
    fn linux_single_bridge_archive_keeps_strict_definitions() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::bridge_archive("pdo.a", "elephc_pdo", false),
            LinkItem::managed_archive("pcre2.a", "pcre2"),
        ]);
        let args = render_linux(&plan);
        assert!(!args.iter().any(|argument| argument == "-Wl,--allow-multiple-definition"));
    }

    /// Verifies exact macOS archives do not trigger implicit Homebrew search paths.
    #[test]
    fn macos_exact_archive_does_not_add_homebrew_paths() {
        let plan = LinkPlan::from_items(vec![LinkItem::managed_archive(
            "/cache/libpcre2.a",
            "pcre2",
        )]);
        let args = render_macos(&plan);
        assert!(!args.contains(&"-L/brew/lib".to_string()));
        assert!(args.contains(&"/cache/libpcre2.a".to_string()));
    }

    /// Verifies macOS keeps legacy Homebrew search paths for named libraries only.
    #[test]
    fn macos_named_library_adds_homebrew_paths() {
        let args = render_macos(&LinkPlan::from_items(vec![LinkItem::named_extern(
            "pcre2-8",
        )]));
        assert!(args.contains(&"-L/brew/lib".to_string()));
        assert!(args.contains(&"-lpcre2-8".to_string()));
    }

    /// Verifies resolved bridge archives preserve the legacy Homebrew search-path behavior.
    #[test]
    fn macos_bridge_archive_adds_homebrew_paths() {
        let args = render_macos(&LinkPlan::from_items(vec![LinkItem::bridge_archive(
            "/cache/libelephc_pdo.a",
            "elephc_pdo",
            false,
        )]));
        assert!(args.contains(&"-L/brew/lib".to_string()));
        assert!(args.contains(&"/cache/libelephc_pdo.a".to_string()));
    }

    /// Verifies every Linux output carries the ELF hardening options, on both
    /// supported architectures, in static and dynamic mode, and for shared
    /// libraries. Without `-z noexecstack` the assembler objects (which have no
    /// `.note.GNU-stack`) make GNU ld mark the stack `RWE`.
    #[test]
    fn linux_outputs_carry_elf_hardening_flags() {
        let static_plan = LinkPlan::from_items(vec![LinkItem::managed_archive("pcre2.a", "pcre2")]);
        let dynamic_plan = LinkPlan::from_items(vec![LinkItem::named_user("sqlite3")]);
        let aarch64 = render_link_command(
            Target::new(Platform::Linux, Arch::AArch64),
            Emit::Executable,
            paths(),
            &static_plan,
            false,
            None,
            &[],
        )
        .arguments_lossy();

        let commands = [
            render_linux(&static_plan),
            render_linux(&dynamic_plan),
            render_linux_cdylib(&dynamic_plan),
            aarch64,
        ];
        for args in commands {
            for flag in LINUX_HARDENING_FLAGS {
                assert!(
                    args.contains(&flag.to_string()),
                    "missing {flag} in Linux link command: {args:?}"
                );
            }
        }
    }

    /// Verifies macOS link commands stay free of the ELF-only hardening options:
    /// `ld64` rejects `-z` entirely, and macOS binaries are already PIE with a
    /// platform-enforced non-executable stack.
    #[test]
    fn macos_command_omits_elf_hardening_flags() {
        let args = render_macos(&LinkPlan::from_items(vec![LinkItem::named_extern("pcre2-8")]));
        for flag in LINUX_HARDENING_FLAGS {
            assert!(
                !args.contains(&flag.to_string()),
                "macOS link command must not carry {flag}: {args:?}"
            );
        }
        assert!(
            !args.iter().any(|argument| argument.contains("-z")),
            "macOS link command must not carry any -z option: {args:?}"
        );
    }

    /// Verifies the test fixture uses ordinary path values accepted by all hosts.
    #[test]
    fn renderer_fixture_paths_are_stable() {
        assert_eq!(PathBuf::from("out"), paths().bin);
    }

    /// External tool output is forwarded to the caller's sink, never to stdout.
    #[cfg(unix)]
    #[test]
    fn tool_stdout_is_forwarded_with_its_stderr() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf out; printf err >&2"]);
        let mut sink = Vec::new();
        let status = execute_tool(&mut command, &mut sink).expect("tool must run");
        assert!(status.success());
        assert_eq!(sink, b"outerr");
    }

    /// A closed output sink must not turn a successful tool into a failed one.
    #[cfg(unix)]
    #[test]
    fn a_failing_sink_keeps_the_tool_status() {
        struct FailingSink;
        impl std::io::Write for FailingSink {
            /// Refuses every write, like a closed pipe.
            fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            }
            /// Has nothing buffered to flush.
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut command = Command::new("sh");
        command.args(["-c", "exit 0"]);
        let status = execute_tool(&mut command, &mut FailingSink).expect("tool must run");
        assert!(status.success());
    }

}

mod linker__linker__inhouse__encode {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::linker::inhouse::encode::encode_instruction;

    /// The `(target, addend)` a case line names, computed independently of the encoder.
    fn expected_target(line: &str) -> Option<(&str, i64)> {
        let operand = if line.contains('@') {
            line.split(|c| c == ' ' || c == ',' || c == '[' || c == ']')
                .find(|piece| piece.contains('@'))?
        } else {
            line.rsplit(' ').next()?
        };
        let name = operand.split('@').next()?;
        let cut = name.bytes().skip(1).position(|b| b == b'+' || b == b'-').map(|p| p + 1);
        match cut {
            Some(at) => Some((&name[..at], name[at..].trim_start_matches('+').parse().ok()?)),
            None => Some((name, 0)),
        }
    }

    /// Every word and fixup here is what Apple's `as` produced for the same line.
    #[test]
    fn encodings_match_the_assembler() {
        let mut wrong = Vec::new();
        for (line, word, kind) in crate::linker::inhouse::encode::tests_table::CASES {
            let got = encode_instruction(line);
            let ok = match got {
                Some(encoded) => {
                    encoded.word == *word
                        && encoded.fixup.map(|f| f.kind) == *kind
                        && match (encoded.fixup, expected_target(line)) {
                            (Some(fixup), Some((target, addend))) => {
                                fixup.target == target && fixup.addend == addend
                            }
                            (None, _) => true,
                            _ => false,
                        }
                }
                None => false,
            };
            if !ok {
                let got = got.map(|e| format!("{:08x} {:?}", e.word, e.fixup));
                wrong.push(format!("{line}: as {word:08x} {kind:?}, encode {got:?}"));
            }
        }
        assert!(wrong.is_empty(), "{} of {} mismatches:\n{}", wrong.len(), crate::linker::inhouse::encode::tests_table::CASES.len(), wrong.join("\n"));
    }

    /// Lines `as` rejects must not get a word of our own invention.
    #[test]
    fn lines_the_assembler_rejects_stay_unhandled() {
        let invented: Vec<String> = crate::linker::inhouse::encode::tests_table::REJECTED
            .iter()
            .filter_map(|line| encode_instruction(line).map(|e| format!("{line}: {:08x}", e.word)))
            .collect();
        assert!(invented.is_empty(), "{} invented:\n{}", invented.len(), invented.join("\n"));
    }

    /// `mov sp, #imm` is the bitmask ORR into SP, never a wide move into the zero register.
    #[test]
    fn mov_immediate_into_sp_is_the_orr_form() {
        for (line, word) in [
            ("mov sp, #0xff", 0xb240_1fff_u32),
            ("mov wsp, #1", 0x3200_03ff),
            ("mov sp, #0x10000", 0xb270_03ff),
        ] {
            assert_eq!(encode_instruction(line).map(|e| e.word), Some(word), "{line}");
        }
    }

    /// Forms `as` rejects must not be encoded.
    #[test]
    fn invalid_forms_are_refused() {
        for line in [
            "mov sp, #0",
            "mov sp, #-1",
            "add x0, x1, #4097",
            "ldr x0, [x1, #-257]",
            "ldp x1, x2, [x3, #4]",
            "ldr x0, [x0, #8]!",
            "mov x0, #0x12345",
            "b",
            "frob x0",
            "ldr x0, [x1",
            "cset x0, al",
        ] {
            assert_eq!(encode_instruction(line), None, "{line}");
        }
    }

}

mod bundles__bundles__manifest {
use crate::bundles::manifest::*;

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::bundles::*;

    /// A small valid manifest for this compiler and `linux-x86_64`.
    fn sample() -> Manifest {
        Manifest {
            format: FORMAT,
            elephc_version: crate::bundles::version().to_string(),
            compiler_build_id: crate::bundles::build_id().to_string(),
            target: "linux-x86_64".to_string(),
            bridges: vec![ManifestBridge {
                bridge: "crypto".to_string(),
                lib_name: "elephc_crypto".to_string(),
                archive: "lib/libelephc_crypto.a".to_string(),
                native_packages: Vec::new(),
            }],
            files: vec![ManifestFile {
                path: "lib/libelephc_crypto.a".to_string(),
                size: 8,
                sha256: "a".repeat(64),
            }],
        }
    }

    /// A manifest survives a JSON round trip and matches this compiler.
    #[test]
    fn manifests_round_trip_and_match() {
        let manifest = sample();
        let parsed = Manifest::parse(&manifest.to_json()).expect("parse");
        assert_eq!(parsed, manifest);
        parsed
            .check_matches("linux-x86_64", &["libelephc_crypto.a".to_string()])
            .expect("matches");
    }

    /// Another target, another build or a missing archive is refused.
    #[test]
    fn mismatched_manifests_are_refused() {
        let manifest = sample();
        assert!(manifest.check_matches("linux-aarch64", &[]).is_err());
        assert!(manifest
            .check_matches("linux-x86_64", &["libelephc_tls.a".to_string()])
            .is_err());
        let mut other_build = sample();
        other_build.compiler_build_id = "0".repeat(16);
        assert!(other_build.check_matches("linux-x86_64", &[]).is_err());
    }

    /// Traversal, absolute paths, unknown roots, duplicates and a bridge outside `files` are
    /// refused at parse time.
    #[test]
    fn malformed_manifests_are_refused() {
        for path in ["../x", "/etc/passwd", "lib/../x", "bin/x", "lib//x", "lib/a\\b"] {
            assert!(check_path(path).is_err(), "{path}");
        }
        let mut duplicate = sample();
        duplicate.files.push(duplicate.files[0].clone());
        assert!(Manifest::parse(&duplicate.to_json()).is_err());
        let mut dangling = sample();
        dangling.bridges[0].archive = "lib/libelephc_tls.a".to_string();
        assert!(Manifest::parse(&dangling.to_json()).is_err());
        let mut future = sample();
        future.format = FORMAT + 1;
        assert!(Manifest::parse(&future.to_json()).is_err());
    }

}

mod bundles__bundles__mod {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::bundles::*;

    /// File names carry the version and the target, and the URL joins without a double slash.
    #[test]
    fn names_follow_the_release_convention() {
        let target = Target::parse("ios-sim-arm64").expect("target");
        let version = version();
        assert_eq!(bundle_file_name(target), format!("elephc-bridges-v{version}-ios-sim-arm64.tar.gz"));
        assert_eq!(index_file_name(), format!("elephc-bridges-v{version}.json"));
        assert_eq!(sums_file_name(), format!("elephc-bridges-v{version}-SHA256SUMS"));
        let settings = BundleSettings {
            cache_root: PathBuf::from("/cache"),
            base_url: "file:///mirror".to_string(),
            offline: false,
        };
        assert_eq!(settings.asset_url("x.json"), "file:///mirror/x.json");
        assert!(default_base_url().starts_with("https://github.com/illegalstudio/elephc/releases/download/v"));
    }

}

mod bundles__bundles__command {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::bundles::*;

    /// Parses `words` as the arguments after `elephc bridges`.
    fn parse(words: &[&str]) -> Result<BridgesParseOutcome, String> {
        parse_bridges_args(&words.iter().map(|word| word.to_string()).collect::<Vec<_>>())
    }

    /// Every command parses with its options; `fetch` and `path` default to the host.
    #[test]
    fn commands_parse_with_their_options() {
        let host = Target::detect_host();
        assert_eq!(parse(&["fetch"]), Ok(BridgesParseOutcome::Command(BridgesCommand::Fetch { target: host })));
        let ios = Target::parse("ios-arm64").expect("target");
        assert_eq!(
            parse(&["path", "--target", "ios-arm64"]),
            Ok(BridgesParseOutcome::Command(BridgesCommand::Path { target: ios }))
        );
        assert_eq!(parse(&["list"]), Ok(BridgesParseOutcome::Command(BridgesCommand::List { target: host })));
        assert_eq!(parse(&["prune"]), Ok(BridgesParseOutcome::Command(BridgesCommand::Prune)));
        assert_eq!(
            parse(&["pack", "--target", "ios-arm64", "--archives", "a", "--notices", "mb=n", "--out", "o"]),
            Ok(BridgesParseOutcome::Command(BridgesCommand::Pack {
                target: ios,
                archives: PathBuf::from("a"),
                notices: vec![("mb".to_string(), PathBuf::from("n"))],
                out: PathBuf::from("o"),
            }))
        );
        assert_eq!(
            parse(&["index", "--out", "dist", "x.tar.gz", "y.tar.gz"]),
            Ok(BridgesParseOutcome::Command(BridgesCommand::Index {
                out: PathBuf::from("dist"),
                bundles: vec![PathBuf::from("x.tar.gz"), PathBuf::from("y.tar.gz")],
            }))
        );
        assert_eq!(parse(&["fetch", "-h"]), Ok(BridgesParseOutcome::Help));
    }

    /// Missing commands, unknown commands and options, misplaced options, missing required
    /// options and malformed values are refused with a message.
    #[test]
    fn malformed_invocations_are_refused() {
        for (words, needle) in [
            (&[][..], "needs a command"),
            (&["unpack"][..], "unknown bridges command"),
            (&["fetch", "--frobnicate"][..], "unknown bridges option"),
            (&["fetch", "--target"][..], "needs a value"),
            (&["fetch", "--target", "mars-z80"][..], "mars-z80"),
            (&["prune", "--target", "ios-arm64"][..], "does not take --target"),
            (&["fetch", "extra"][..], "no positional"),
            (&["pack", "--target", "ios-arm64", "--out", "o"][..], "needs --archives"),
            (&["pack", "--target", "ios-arm64", "--archives", "a", "--notices", "bad", "--out", "o"][..], "NAME=DIR"),
            (&["index", "--out", "o"][..], "at least one bundle"),
            (&["index", "x.tar.gz"][..], "needs --out"),
        ] {
            let error = parse(words).expect_err("refused");
            assert!(error.contains(needle), "{words:?}: {error}");
        }
    }

}

mod bundles__bundles__transport {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::bundles::*;

    /// A temporary directory for one test, removed by the caller.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("elephc_bundle_transport_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch");
        dir
    }

    /// A `file://` asset is copied with its size and digest; a missing one is unavailable, an
    /// oversized one refused, and other schemes are refused.
    #[test]
    fn file_assets_are_copied_and_bounded() {
        let dir = scratch("file");
        let source = dir.join("asset");
        std::fs::write(&source, b"abc").expect("write asset");
        let url = format!("file://{}", source.display());
        let fetched = fetch(&url, &dir.join("copy"), 3).expect("copy");
        assert_eq!(fetched.size, 3);
        assert_eq!(fetched.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let missing = fetch(&format!("file://{}", dir.join("nope").display()), &dir.join("x"), 3)
            .expect_err("missing asset");
        assert_eq!(missing.kind, BundleErrorKind::Unavailable);
        let large = fetch(&url, &dir.join("small"), 2).expect_err("over the limit");
        assert_eq!(large.kind, BundleErrorKind::Corrupt);
        assert!(fetch("http://example.invalid/x", &dir.join("y"), 3).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Starts a loopback HTTPS server presenting the shared test identity and answering
    /// `/asset` with `abc`, `/large` with `abcd`, `/missing` with 404, `/forbidden` with 403,
    /// and `/flaky` with 503 once and `abc` afterwards. Returns its base URL.
    fn spawn_https_server() -> String {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let certs = rustls_pemfile::certs(&mut include_str!("../tests/fixtures/tls/elephc-test.crt").as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .expect("parse the test certificate");
        let key = rustls_pemfile::private_key(&mut include_str!("../tests/fixtures/tls/elephc-test.key").as_bytes())
            .expect("read the test key")
            .expect("a test key");
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("server identity");
        let config = Arc::new(config);
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
        let port = listener.local_addr().expect("local address").port();
        let flaky = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let Ok(connection) = rustls::ServerConnection::new(config.clone()) else { continue };
                let mut tls = rustls::StreamOwned::new(connection, stream);
                let mut request = Vec::new();
                let mut byte = [0_u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    match tls.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => break,
                    }
                }
                let line = String::from_utf8_lossy(&request);
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, body): (&str, &[u8]) = match path.as_str() {
                    "/asset" => ("200 OK", b"abc"),
                    "/large" => ("200 OK", b"abcd"),
                    "/forbidden" => ("403 Forbidden", b""),
                    "/flaky" if flaky.fetch_add(1, Ordering::SeqCst) == 0 => ("503 Service Unavailable", b""),
                    "/flaky" => ("200 OK", b"abc"),
                    _ => ("404 Not Found", b""),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = tls.write_all(head.as_bytes());
                let _ = tls.write_all(body);
                let _ = tls.flush();
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        });
        format!("https://127.0.0.1:{port}")
    }

    /// Over real TLS, an asset is downloaded with its size and digest, a 404 is final and
    /// unavailable, a 503 is retried, a 403 fails without retry, and an oversized body is
    /// refused. The client skips certificate checks, which are WebPKI's and not under test.
    #[test]
    fn https_assets_follow_the_status_rules() {
        let dir = scratch("https");
        let base = spawn_https_server();
        let client = agent(ureq::tls::TlsConfig::builder().disable_verification(true).build());
        let fetched = fetch_https(&client, &format!("{base}/asset"), &dir.join("asset"), 3).expect("download");
        assert_eq!(fetched.size, 3);
        assert_eq!(fetched.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(std::fs::read(dir.join("asset")).expect("read download"), b"abc");
        let missing = fetch_https(&client, &format!("{base}/missing"), &dir.join("missing"), 3).expect_err("404");
        assert_eq!(missing.kind, BundleErrorKind::Unavailable, "{}", missing.message);
        let flaky = fetch_https(&client, &format!("{base}/flaky"), &dir.join("flaky"), 3).expect("retried");
        assert_eq!(flaky.size, 3);
        let forbidden = fetch_https(&client, &format!("{base}/forbidden"), &dir.join("forbidden"), 3).expect_err("403");
        assert_eq!(forbidden.kind, BundleErrorKind::Network);
        assert!(forbidden.message.contains("HTTP 403"), "{}", forbidden.message);
        let large = fetch_https(&client, &format!("{base}/large"), &dir.join("large"), 3).expect_err("too large");
        assert_eq!(large.kind, BundleErrorKind::Corrupt);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The production client refuses the loopback server's self-signed certificate: only the
    /// WebPKI roots are trusted.
    #[test]
    fn https_rejects_untrusted_certificates() {
        let dir = scratch("untrusted");
        let base = spawn_https_server();
        let error = fetch(&format!("{base}/asset"), &dir.join("asset"), 3).expect_err("untrusted");
        assert_eq!(error.kind, BundleErrorKind::Network, "{}", error.message);
        let _ = std::fs::remove_dir_all(&dir);
    }

}

mod link_plan__link_plan {

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
    use crate::link_plan::*;

    /// Verifies exact managed archives preserve caller order and static Linux mode.
    #[test]
    fn managed_archive_order_remains_static() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::managed_archive("shim.a", "pcre2"),
            LinkItem::managed_archive("posix.a", "pcre2"),
            LinkItem::managed_archive("pcre2.a", "pcre2"),
        ]);

        assert_eq!(plan.linux_mode(), &LinuxLinkMode::Static);
        let paths: Vec<&str> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, .. } => path.to_str(),
                _ => None,
            })
            .collect();
        assert_eq!(paths, vec!["shim.a", "posix.a", "pcre2.a"]);
    }

    /// Verifies every named-library origin selects dynamic Linux mode with provenance.
    #[test]
    fn named_libraries_select_dynamic_mode() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_user("sqlite3"),
            LinkItem::named_extern("curl"),
            LinkItem::named_runtime("z"),
        ]);

        let LinuxLinkMode::Dynamic { reasons } = plan.linux_mode() else {
            panic!("named libraries must select dynamic mode");
        };
        assert_eq!(reasons.len(), 3);
        assert!(reasons[0].contains("user"));
        assert!(reasons[1].contains("extern"));
        assert!(reasons[2].contains("runtime"));
    }

    /// Verifies bridge archives remain dynamically conservative while paths and frameworks do not.
    #[test]
    fn bridge_archive_is_dynamic_but_metadata_items_are_neutral() {
        let neutral = LinkPlan::from_items(vec![
            LinkItem::SearchPath(PathBuf::from("/native/lib")),
            LinkItem::Framework("Security".to_string()),
        ]);
        assert_eq!(neutral.linux_mode(), &LinuxLinkMode::Static);

        let bridge = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            "/native/lib/libelephc_tls.a",
            "elephc_tls",
            true,
        )]);
        assert!(matches!(
            bridge.linux_mode(),
            LinuxLinkMode::Dynamic { reasons } if reasons == &vec!["Elephc bridge `elephc_tls`".to_string()]
        ));
        assert!(bridge.needs_default_macos_library_paths());
        assert!(!LinkPlan::from_items(vec![LinkItem::managed_archive(
            "/native/lib/libpcre2.a",
            "pcre2",
        )])
        .needs_default_macos_library_paths());
    }

    /// Verifies Magician's embedded Rust dependencies replace duplicate standalone bridge inputs.
    #[test]
    fn magician_suppresses_embedded_crypto_and_phar_archives() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("elephc_crypto"),
            LinkItem::bridge_archive("libelephc_phar.a", "elephc_phar", false),
            LinkItem::named_runtime("elephc_magician"),
            LinkItem::named_user("sqlite3"),
        ]);

        let normalized = plan.without_redundant_embedded_bridges();
        let names: Vec<&str> = normalized
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { name, .. } => Some(name.as_str()),
                LinkItem::StaticArchive {
                    origin: LinkOrigin::Bridge { name },
                    ..
                } => Some(name.as_str()),
                LinkItem::StaticArchive { .. }
                | LinkItem::SearchPath(_)
                | LinkItem::Framework(_)
                | LinkItem::UndefinedSymbol { .. } => None,
            })
            .collect();

        assert_eq!(names, vec!["elephc_magician", "sqlite3"]);
    }

    /// Verifies standalone crypto and Phar bridges remain when Magician is not requested.
    #[test]
    fn embedded_dependencies_remain_without_their_container() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("elephc_crypto"),
            LinkItem::named_runtime("elephc_phar"),
        ]);

        assert_eq!(plan.without_redundant_embedded_bridges(), plan);
    }

}

mod link_planning__link_planning {
use std::path::PathBuf;
use elephc_core::runtime_features::LinkRequirement;
use elephc_core::native_deps::ResolvedNativePackage;
use crate::link_plan::{LinkItem, LinkOrigin, LinkPlan};

    use std::path::Path;

    use crate::link_planning::*;
    use crate::link_plan::LinuxLinkMode;

    /// Returns empty inputs with only supplied managed/runtime requirements.
    fn managed_inputs<'a>(
        runtime_requirements: &'a [LinkRequirement],
        managed_packages: &'a [ResolvedNativePackage],
    ) -> LinkPlanningInputs<'a> {
        LinkPlanningInputs {
            user_libraries: &[],
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &[],
            runtime_requirements,
            managed_packages,
            forced_bridges: &[],
            web: false,
        }
    }

    /// A detected fileinfo bridge forces its strong warning symbol before the archives,
    /// so libmagic's weak stderr default can never satisfy the call first.
    #[test]
    fn fileinfo_bridge_forces_the_strong_warning_symbol() {
        let checker = ["elephc_fileinfo".to_string()];
        let inputs = LinkPlanningInputs {
            checker_libraries: &checker,
            ..managed_inputs(&[], &[])
        };
        let plan = build(inputs);
        assert!(matches!(
            plan.items().first(),
            Some(LinkItem::UndefinedSymbol { name, .. }) if name == "elephc_libmagic_warn"
        ));
    }

    /// The hosted engine archive keeps its place after the extension archives but
    /// keeps its bridge identity, so a second Rust bridge makes the Linux link
    /// allow the duplicate runtime members both archives carry.
    #[test]
    fn hosted_engine_archive_keeps_bridge_identity_after_extensions() {
        let package = |name: &str, archive: &str| ResolvedNativePackage {
            package: name.to_string(),
            artifact_root: PathBuf::from("/cache"),
            archives: vec![PathBuf::from(archive)],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let packages = [
            package("extension:demo", "/cache/libdemo.a"),
            package(HOSTED_ENGINE_PACKAGE, "/cache/libelephc_zend.a"),
        ];
        let plan = build(managed_inputs(&[], &packages));
        let items = plan.items();
        let extension = items
            .iter()
            .position(|item| matches!(item, LinkItem::StaticArchive { origin: LinkOrigin::ManagedNative { .. }, .. }))
            .expect("extension archive");
        let engine = items
            .iter()
            .position(|item| matches!(item, LinkItem::StaticArchive { origin: LinkOrigin::Bridge { name }, .. } if name == "elephc_zend"))
            .expect("engine keeps bridge origin");
        assert!(extension < engine);
    }

    /// Verifies managed PCRE2 archives retain exact shim/POSIX/8-bit order and static mode.
    #[test]
    fn managed_pcre2_plan_preserves_catalog_archive_order() {
        let package = ResolvedNativePackage {
            package: "pcre2".to_string(),
            artifact_root: PathBuf::from("/cache/pcre2"),
            archives: vec![
                PathBuf::from("/cache/pcre2/lib/libelephc_pcre2_shim.a"),
                PathBuf::from("/cache/pcre2/lib/libpcre2-posix.a"),
                PathBuf::from("/cache/pcre2/lib/libpcre2-8.a"),
            ],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let requirements = [LinkRequirement::NativePackage("pcre2")];
        let packages = [package];
        let plan = build(managed_inputs(&requirements, &packages));

        let archives: Vec<&Path> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, origin, .. }
                    if matches!(origin, LinkOrigin::ManagedNative { package } if package == "pcre2") =>
                {
                    Some(path.as_path())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            archives,
            vec![
                Path::new("/cache/pcre2/lib/libelephc_pcre2_shim.a"),
                Path::new("/cache/pcre2/lib/libpcre2-posix.a"),
                Path::new("/cache/pcre2/lib/libpcre2-8.a"),
            ]
        );
        assert_eq!(plan.linux_mode(), &LinuxLinkMode::Static);
    }

    /// THE PRODUCTION PLANNER IS IMMUNE TO THE ORDERING BUG THAT BROKE THE CODEGEN HARNESS,
    /// and this pins that rather than leaving it as a happy accident.
    ///
    /// The harness used to emit managed packages as `-l` NAMES through the same dedupe set
    /// every other named input shares, so a `-lz` planned earlier for `fopen()` suppressed
    /// the managed zlib and left nothing after `libssh2.a` to resolve `deflateInit_` — a
    /// hard failure under GNU ld, invisible under Apple's re-scanning ld64. This planner
    /// never had that hole: managed packages become `LinkItem::managed_archive` with exact
    /// paths, which are pushed unconditionally and never consulted against `named`. The
    /// assertions below are what must stay true for that to remain the case.
    #[test]
    fn managed_archives_survive_an_earlier_system_library_of_the_same_name() {
        let managed = |name: &str, archives: &[&str]| ResolvedNativePackage {
            package: name.to_string(),
            artifact_root: PathBuf::from(format!("/cache/{name}")),
            archives: archives.iter().map(PathBuf::from).collect(),
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        // The order `native_deps::resolver` produces for a lone `curl` requirement.
        let packages = [
            managed("curl", &["/cache/curl/lib/libcurl.a"]),
            managed("libssh2", &["/cache/libssh2/lib/libssh2.a"]),
            managed("openssl", &["/cache/openssl/lib/libssl.a", "/cache/openssl/lib/libcrypto.a"]),
            managed("zlib", &["/cache/zlib/lib/libz.a"]),
            managed("nghttp2", &["/cache/nghttp2/lib/libnghttp2.a"]),
        ];
        // What `fopen($path, …)` and `gzinflate()` contribute, ahead of the managed chain.
        let requirements = [
            LinkRequirement::SystemLibrary("z".to_string()),
            LinkRequirement::SystemLibrary("bz2".to_string()),
        ];
        let plan = build(managed_inputs(&requirements, &packages));

        let archives: Vec<String> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, .. } => {
                    Some(path.file_name()?.to_string_lossy().into_owned())
                }
                _ => None,
            })
            .collect();
        // The early `-lz` removed nothing: every managed archive is still present.
        assert_eq!(
            archives,
            vec![
                "libcurl.a",
                "libssh2.a",
                "libssl.a",
                "libcrypto.a",
                "libz.a",
                "libnghttp2.a",
            ]
        );
        let at = |needle: &str| archives.iter().position(|name| name == needle).unwrap();
        // GNU ld scans once, left to right: a dependency must follow its dependent.
        assert!(at("libssh2.a") < at("libz.a"));
        assert!(at("libssh2.a") < at("libssl.a"));
        assert!(at("libcurl.a") < at("libnghttp2.a"));
        // And the system `-lz` the fixture asked for is still there, exactly once.
        let named: Vec<&str> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(named, vec!["z", "bz2"]);
    }

    /// The xml bridge is planned exactly like curl: the `elephc_xml` bridge is a named
    /// input (forced by `--with-xml` or detected through the prelude's extern block), and
    /// the managed `libxml2` package `pipeline::backend` splices in for it lands AFTER the
    /// bridge as exact archives in the catalog's link order — the Elephc-owned shim first
    /// (it references `xml*` symbols `libxml2.a` must then satisfy), the library second.
    /// GNU ld scans once, left to right, so `bridge -> shim -> libxml2` is the only order
    /// that links on Linux; ld64 would accept any.
    #[test]
    fn managed_libxml2_follows_the_xml_bridge_in_shim_then_library_order() {
        let package = ResolvedNativePackage {
            package: "libxml2".to_string(),
            artifact_root: PathBuf::from("/cache/libxml2"),
            archives: vec![
                PathBuf::from("/cache/libxml2/lib/libelephc_libxml2_shim.a"),
                PathBuf::from("/cache/libxml2/lib/libxml2.a"),
            ],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let forced = ["elephc_xml".to_string()];
        let packages = [package];
        let plan = build(LinkPlanningInputs {
            user_libraries: &[],
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &[],
            runtime_requirements: &[],
            managed_packages: &packages,
            forced_bridges: &forced,
            web: false,
        });

        let items = plan.items();
        let bridge = items
            .iter()
            .position(|item| {
                matches!(item, LinkItem::NamedLibrary { name, origin: LinkOrigin::Bridge { .. } } if name == "elephc_xml")
            })
            .expect("--with-xml plans the elephc_xml bridge");
        let managed: Vec<(usize, &Path)> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                LinkItem::StaticArchive { path, origin, .. }
                    if matches!(origin, LinkOrigin::ManagedNative { package } if package == "libxml2") =>
                {
                    Some((index, path.as_path()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            managed.iter().map(|(_, path)| *path).collect::<Vec<_>>(),
            vec![
                Path::new("/cache/libxml2/lib/libelephc_libxml2_shim.a"),
                Path::new("/cache/libxml2/lib/libxml2.a"),
            ]
        );
        assert!(
            managed.iter().all(|(index, _)| *index > bridge),
            "managed libxml2 archives must follow the bridge: {items:?}"
        );
        // Nothing here names `xml2`/`iconv` as a `-l` lookup: the Apple-only `-liconv`
        // is added by bridge resolution (`linker::bridges`), never by planning, and a
        // system `-lxml2` fallback does not exist.
        assert!(
            !items.iter().any(|item| {
                matches!(item, LinkItem::NamedLibrary { name, .. } if name == "xml2" || name == "iconv")
            }),
            "{items:?}"
        );
    }

    /// Verifies user, extern, bridge, and runtime named inputs keep distinct provenance.
    #[test]
    fn link_plan_classifies_non_managed_origins() {
        let user_libraries = ["sqlite3".to_string()];
        let checker_libraries = ["curl".to_string(), "elephc_crypto".to_string()];
        let runtime_requirements = [
            LinkRequirement::Bridge("elephc_phar"),
            LinkRequirement::SystemLibrary("z".to_string()),
        ];
        let plan = build(LinkPlanningInputs {
            user_libraries: &user_libraries,
            user_search_paths: &[],
            user_frameworks: &[],
            checker_libraries: &checker_libraries,
            runtime_requirements: &runtime_requirements,
            managed_packages: &[],
            forced_bridges: &[],
            web: false,
        });
        let origins: Vec<&LinkOrigin> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { origin, .. } => Some(origin),
                _ => None,
            })
            .collect();

        assert!(matches!(origins[0], LinkOrigin::User));
        assert!(matches!(origins[1], LinkOrigin::Extern));
        assert!(matches!(origins[2], LinkOrigin::Bridge { name } if name == "elephc_crypto"));
        assert!(matches!(origins[3], LinkOrigin::Bridge { name } if name == "elephc_phar"));
        assert!(matches!(origins[4], LinkOrigin::Runtime));
        assert!(matches!(plan.linux_mode(), LinuxLinkMode::Dynamic { .. }));
    }

}

mod linker__linker__inhouse__tests {
//! Tests for the in-tree Mach-O assembler: line handling, layout, and an end-to-end program
//! assembled both ways (here and by `as`), linked and run.

use crate::linker::inhouse::{assemble, WRITE_NAME_HASHES, INSTRUCTIONS_PARSED, read_build_version_in};
use crate::linker::inhouse::encode;
use crate::linker::inhouse::decode_ascii;
use crate::linker::inhouse::{integer, layout, numeric_target, label_difference, Names, padding, assemble_parts_two_pass, strip_trailing_comment, lines};
use crate::linker::in_tree::{counters, AsmMode};
use crate::linker::bundle_contents::IOS_BRIDGE_LIBS;

use std::path::{Path, PathBuf};
use std::ffi::OsStr;
use std::sync::Mutex;
use std::process::{Output, Command};
use std::fs;
use crate::linker::chunked_assembly::Staging;
use crate::linker::chunked_assembly::run;
use crate::linker::bridges::rebuild_supersedes;
use crate::linker::bridges::{bridge_for_library, resolve_with, BridgeLinkMetadata, validate_archive_path, publish_archive};
use crate::link_plan::{LinkPlan, LinkItem, LinkOrigin};
use crate::linker::bridges::{plan_requires_library, BridgeResolution};
use crate::linker::chunked_assembly::{should_chunk, LARGE_ASSEMBLY_BYTES, symbol_tokens, assemble_partitioned};
use crate::linker::locator::{set_active, active, source_tree_output_dirs, source_tree_output_dirs_with, library_bridge_target_dir};
use crate::linker::archive_dedup::run_archive_tool;
use crate::linker::sdk::{parse_sdk_settings_version, sdk_settings_version, direct_linker_candidates, validate_macos_sdk_path};
use crate::linker::archive_dedup::create_private_scratch;
use crate::linker::native_packages::BRIDGE_NATIVE_PACKAGES;
use crate::linker::pdo::cargo_features;
use crate::linker::command::LinkPaths;
use crate::bundles::command::{BridgesParseOutcome, parse_bridges_args, BridgesCommand};
use crate::bundles::transport::fetch;
use std::io::{Read, Write};
use crate::linker::bridges::{run_bridge_cargo, rebuild_once};
use crate::bundles::transport::{agent, fetch_https};
use crate::linker::libsystem_stub::{parse_tbd, flatten, stub_root, cache_key, plan_allows_stub, images_match, stub_root_in, verify_probe_path, link_with_stub, StubMode};
use elephc_core::platform::{Platform, Arch, Target};
use elephc_monitoring_contract::{MonitoringPolicy, IoKind, WaitPolicy, TraceContextPolicy};
use crate::linker::bridges::{cargo_output_dir, path_dependency_dirs, workspace_dependencies, BRIDGES};
use crate::linker::*;

/// Writing the object hashes each relocation's target name once and each label's name twice
/// (export, slot), however many relocations share a target: the loop that adds the relocations
/// reads their symbols from slots. It used to hash every relocation twice more (a referenced
/// set, then a by-name symbol map).
#[test]
fn object_writer_hashes_each_relocation_name_once() {
    let relocations = 400;
    let mut text = String::from(".globl _main\n.p2align 2\n_main:\n");
    for index in 0..relocations {
        text.push_str(if index % 2 == 0 { "    bl _external\n" } else { "    adrp x9, Ltable@PAGE\n" });
    }
    text.push_str("Llocal:\n    ret\n.data\nLtable:\n    .quad 0\n");
    WRITE_NAME_HASHES.with(|cell| cell.set(0));
    crate::linker::inhouse::assemble(&text).expect("the in-tree assembler handles the listing");
    let hashes = WRITE_NAME_HASHES.with(|cell| cell.get());
    let labels = 3;
    assert!(
        hashes <= relocations + 2 * labels,
        "{hashes} name hashes for {relocations} relocations and {labels} labels"
    );
}

/// An address load's two relocations share one name hash, and an assembler-local label nothing
/// exports or relocates against costs none: 200 `adrp`/`add` pairs and 300 branch-target `L`
/// labels hash about 200 names, not 400 plus two per label.
#[test]
fn object_writer_skips_local_labels_and_repeated_pair_targets() {
    let pairs = 200;
    let mut text = String::from(".globl _main\n.p2align 2\n_main:\n");
    for index in 0..pairs {
        text.push_str(&format!(
            "    adrp x9, _sym{index}@PAGE\n    add x9, x9, _sym{index}@PAGEOFF\n"
        ));
    }
    for index in 0..300 {
        text.push_str(&format!("    b Lnext{index}\nLnext{index}:\n"));
    }
    text.push_str("    adrp x9, Ltable@PAGE\n    ret\n.data\nLtable:\n    .quad 0\n");
    WRITE_NAME_HASHES.with(|cell| cell.set(0));
    let object = crate::linker::inhouse::assemble(&text).expect("the in-tree assembler handles the listing");
    let hashes = WRITE_NAME_HASHES.with(|cell| cell.get());
    assert!(hashes <= pairs + 10, "{hashes} name hashes for {pairs} address loads");
    // The symbol string table: every target is named; neither the branch targets nor the relocated
    // `L` label are (as `as` does, the label is addressed as an offset from the section's `ltmp`
    // symbol).
    let names = |name: &str| object.windows(name.len() + 1).any(|window| *window == [name.as_bytes(), b"\0"].concat());
    assert!(names("_main") && names("_sym0") && names("_sym199") && names("ltmp1"));
    assert!(!names("Ltable") && !names("Lnext0") && !names("Lnext299"));
}

/// An instruction text with no symbolic operand is parsed once per slice: repeats take the word
/// from the cache, and a text with a fixup is parsed every time, since its target resolves per
/// line. The words written are the ones a fresh parse gives.
#[test]
fn repeated_plain_instructions_are_parsed_once() {
    let mut text = String::from(".globl _main\n_main:\n");
    for _ in 0..50 {
        text.push_str("    ldr x0, [x29, #-16]\n    add x1, x0, #1\n    bl _main\n");
    }
    text.push_str("    ret\n");
    crate::linker::inhouse::INSTRUCTIONS_PARSED.with(|count| count.set(0));
    let object = crate::linker::inhouse::assemble(&text).expect("assembles");
    let parsed = crate::linker::inhouse::INSTRUCTIONS_PARSED.with(std::cell::Cell::get);
    // Two plain texts once each, `bl _main` 50 times, `ret` once.
    assert_eq!(parsed, 53, "{parsed} instruction texts parsed");
    // Every repeat carries the freshly parsed word: the 50 `ldr`/`add` pairs sit in the text
    // section, three words apart.
    let pair: Vec<u8> = ["ldr x0, [x29, #-16]", "add x1, x0, #1"]
        .iter()
        .flat_map(|line| crate::linker::inhouse::encode::encode_instruction(line).unwrap().word.to_le_bytes())
        .collect();
    let pairs = object.windows(pair.len()).filter(|window| *window == pair.as_slice()).count();
    assert_eq!(pairs, 50, "{pairs} encoded ldr/add pairs");
}

/// `.ascii` operands decode the escapes the data section writes, and refuse what `as` reads
/// differently: two comma-separated strings are not one.
#[test]
fn ascii_operands_decode_the_emitted_escapes() {
    let mut out = Vec::new();
    decode_ascii(r#""a\n\t\\\"\000\177z""#, &mut out).expect("decodes");
    assert_eq!(out, b"a\n\t\\\"\0\x7fz");
    assert!(decode_ascii(r#""unterminated"#, &mut Vec::new()).is_none());
    assert!(decode_ascii(r#""a", "b""#, &mut Vec::new()).is_none());
}

/// A leading zero makes a literal octal as in `as`; `.byte 010` is 8 and `.quad 0755` is 0x1ed.
/// The forms the in-tree assembler does not model are refused, never given another meaning.
#[test]
fn leading_zero_literals_are_octal_and_subsections_are_refused() {
    assert_eq!(integer("010"), Some(8));
    assert_eq!(integer("0755"), Some(0x1ed));
    assert_eq!(integer("0"), Some(0));
    assert_eq!(integer("-010"), Some(-8));
    assert_eq!(integer("08"), None);
    let text = ".globl _main\n.p2align 2\n_main:\n    bl _main\n    ret\n.subsections_via_symbols\n";
    assert!(assemble(text).is_err(), "`as` relocates the branch under this flag");
}

/// A `.quad` above the signed range is a bit pattern: the Demo's data has `u64::MAX`.
#[test]
fn integers_cover_the_whole_unsigned_range() {
    assert_eq!(integer("18446744073709551615"), Some(-1));
    assert_eq!(integer("-1"), Some(-1));
    assert_eq!(integer("0xffffffffffffffff"), Some(-1));
    assert_eq!(integer("18446744073709551616"), None);
}

/// Numeric labels resolve forward and backward from the referencing line.
#[test]
fn numeric_labels_resolve_by_direction() {
    let text = "1:\n    mov x0, x1\n1:\n    mov x0, x2\n    mov x0, x3\n1:\n";
    let layout = layout(text).expect("layout");
    // Line indexes: 0 `1:`, 1 mov, 2 `1:`, 3 mov, 4 mov, 5 `1:`.
    assert_eq!(numeric_target(&layout, "1b", 4).map(|p| p.offset), Some(4));
    assert_eq!(numeric_target(&layout, "1f", 4).map(|p| p.offset), Some(12));
    assert_eq!(numeric_target(&layout, "1b", 1).map(|p| p.offset), Some(0));
    assert!(numeric_target(&layout, "1f", 5).is_none());
}

/// Alignment pads code with `nop` and data with zeros, and `L1 - L2` folds to a constant.
#[test]
fn layout_aligns_and_folds_label_differences() {
    let text = ".data\nLa:\n    .byte 1\n.p2align 3\nLb:\n    .quad 7\n    .long Lb - La\n";
    let layout = layout(text).expect("layout");
    assert_eq!(layout.labels["Lb"].offset, 8);
    assert_eq!(label_difference(&layout, "Lb - La", Names::IDENTITY), Some(8));
    assert_eq!(padding(13, 3), 3);
    assert_eq!(padding(16, 3), 0);
}

/// The single pass places labels while it emits, and resolves what needed a later label after:
/// forward and backward branches (named and numeric), external calls, `A - B` data operands in
/// either order, several operands on one line, commons and alignment. Its object is byte for byte
/// the two-pass assembler's, relocations and their order included; so is its refusal of a
/// listing it cannot assemble.
#[test]
fn one_pass_matches_two_pass() {
    let listings = [
        r#".globl _main
.p2align 2
_main:
    stp x29, x30, [sp, #-32]!
    b.eq Llater
    cbz x1, 2f
    tbnz x2, #3, Llater
    bl _external
    bl _helper
    adrp x9, _counter@PAGE
    add x9, x9, _counter@PAGEOFF
    adrp x10, Ltable@PAGE
    ldr x1, [x10, Ltable@PAGEOFF]
1:
    subs x3, x3, #1
    b.ne 1b
2:
    b 3f
    mov x0, #9
3:
    adr x4, Llater
Llater:
    ldp x29, x30, [sp], #32
    ret
_helper:
    b _main
    mov x0, #42
    ret
.data
.comm _counter, 8, 3
Lmsg:
    .ascii "hello\n"
    .long Ltable - Lmsg, Lend - Lmsg
.p2align 3
Ltable:
    .quad 0, Lmsg, _external+8, Lend - Ltable
    .quad Lmsg
    .long Ltable - Lmsg
Lend:
    .byte 1, 2, 3
"#,
        "1:\n    mov x0, x1\n1:\n    mov x0, x2\n    b 1b\n    b 1f\n1:\n    ret\n",
        ".section __TEXT,__cstring\n",
        "    b.eq _undefined_short\n",
        ".data\n    mov x0, x1\n",
    ];
    for listing in listings {
        let one = crate::linker::inhouse::assemble_parts(&[listing], Names::IDENTITY);
        let two = crate::linker::inhouse::assemble_parts_two_pass(&[listing], Names::IDENTITY);
        match (&one, &two) {
            (Ok(one), Ok(two)) => assert!(one == two, "objects differ for:\n{listing}"),
            (Err(_), Err(_)) => {}
            _ => panic!("one pass {:?} vs two pass {:?} for:\n{listing}", one.is_ok(), two.is_ok()),
        }
    }
    // The same listing cut into parts at line boundaries assembles the same.
    let whole = crate::linker::inhouse::assemble_parts(&[listings[0]], Names::IDENTITY).expect("assembles");
    let lines: Vec<&str> = listings[0].split_inclusive('\n').collect();
    let parts: Vec<String> = lines.chunks(5).map(|chunk| chunk.concat()).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    assert!(crate::linker::inhouse::assemble_parts(&parts, Names::IDENTITY).expect("assembles") == whole);
}

/// A directive or section the assembler does not model hands the slice back to `as`.
#[test]
fn unknown_directives_are_unsupported() {
    assert!(assemble(".section __TEXT,__cstring\n").is_err());
    assert!(assemble(".data\n    mov x0, x1\n").is_err());
}

/// A small program that exercises every relocation the compiler's listings use, local and
/// numeric branches, `.quad` pointers, `.comm` and alignment: assembled here and by `as`, both
/// linked and run, the two must behave identically.
#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn inhouse_object_runs_like_the_assembler_one() {
    let listing = r#".globl _main
.p2align 2
_main:
    stp x29, x30, [sp, #-32]!
    mov x29, sp
    bl _helper
    adrp x9, _counter@PAGE
    add x9, x9, _counter@PAGEOFF
    str x0, [x9]
    adrp x10, _table@PAGE
    add x10, x10, _table@PAGEOFF
    ldr x1, [x10, #8]
    mov x2, #6
    mov x0, #1
    bl _write
    mov x3, #3
1:
    subs x3, x3, #1
    b.ne 1b
    cbz x3, 2f
    mov x0, #9
2:
    adrp x9, _counter@PAGE
    ldr x0, [x9, _counter@PAGEOFF]
    sub x0, x0, #42
    ldp x29, x30, [sp], #32
    ret
_helper:
    mov x0, #42
    ret
.data
.comm _counter, 8, 3
Lmsg:
    .ascii "hello\n"
.p2align 3
_table:
    .quad 0
    .quad Lmsg
    .long _table - Lmsg
"#;
    let dir = crate::linker::archive_dedup::create_private_dir("elephc-inhouse-e2e-")
        .expect("a private scratch directory");
    let source = dir.join("prog.s");
    std::fs::write(&source, listing).unwrap();
    let ours = dir.join("ours.o");
    std::fs::write(&ours, assemble(listing).expect("the in-tree assembler handles the listing")).unwrap();
    let theirs = dir.join("theirs.o");
    let status = std::process::Command::new("as")
        .args(["-arch", "arm64", "-o"])
        .arg(&theirs)
        .arg(&source)
        .status()
        .unwrap();
    assert!(status.success());
    let mut outputs = Vec::new();
    for (object, exe) in [(&ours, dir.join("ours")), (&theirs, dir.join("theirs"))] {
        let link = std::process::Command::new("cc").arg(object).arg("-o").arg(&exe).output().unwrap();
        if std::env::var_os("ELEPHC_INHOUSE_KEEP").is_some() && !link.status.success() {
            eprintln!("kept {}", dir.display());
            continue;
        }
        assert!(link.status.success(), "link {}: {}", object.display(), String::from_utf8_lossy(&link.stderr));
        assert!(link.stderr.is_empty(), "the linker warned: {}", String::from_utf8_lossy(&link.stderr));
        let run = std::process::Command::new(&exe).output().unwrap();
        outputs.push((run.status.code(), run.stdout));
    }
    if std::env::var_os("ELEPHC_INHOUSE_KEEP").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0], (Some(0), b"hello\n".to_vec()));
}

/// The call-site table of the mixed numeric helpers (`.pushsection __DATA,__numsite`) becomes its
/// own live-support Mach-O section: the linker keeps its pairs only while the code they point at
/// is live, as it does for `__eh_frame` records, so a dead function takes its table entry with
/// it under `-dead_strip`. The text continues after `.popsection` where it left off.
#[test]
fn call_site_table_is_a_live_support_section_with_a_relocated_pair_per_call() {
    let text = ".globl _main\n.p2align 2\n_main:\n    bl _helper\nLret:\n.pushsection __DATA,__numsite,regular,live_support\n.p2align 3\n    .quad Lret\n    .quad _record\n.popsection\n    ret\n.data\n_record:\n    .quad 0\n";
    let object = assemble(text).expect("the in-tree assembler handles the call-site table");
    let name = b"__numsite\0";
    let at = object
        .windows(name.len())
        .position(|window| window == name)
        .expect("the object has a __numsite section");
    let word = |offset: usize| u32::from_le_bytes(object[at + offset..at + offset + 4].try_into().unwrap());
    assert_eq!(word(40), 16, "one pair of words");
    assert_eq!(word(60), 2, "both words are relocated");
    assert_ne!(word(64) & object::macho::S_ATTR_LIVE_SUPPORT, 0, "the section is live-support");
}

/// Trailing `;` and `//` comments are dropped from instruction and label lines, and left alone in
/// directives, whose string operands may contain either marker.
#[test]
fn trailing_comments_are_stripped_except_in_directives() {
    assert_eq!(strip_trailing_comment("mov x0, #1    ; why"), "mov x0, #1");
    assert_eq!(strip_trailing_comment("_f: // entry"), "_f:");
    assert_eq!(strip_trailing_comment("bl _f"), "bl _f");
    assert_eq!(strip_trailing_comment("; only a comment"), "");
    assert_eq!(strip_trailing_comment(".ascii \"a;b//c\""), ".ascii \"a;b//c\"");
    assert_eq!(strip_trailing_comment("cmp w9, #';'   ; semicolon"), "cmp w9, #';'");
    let object = assemble(".globl _f\n_f:\n    ret   ; done\n").expect("comment after an instruction");
    assert_eq!(object, assemble(".globl _f\n_f:\n    ret\n").expect("without the comment"));
}

/// A double quote before a comment marker keeps the line whole, so a marker inside a string is
/// never cut; the parser then handles or refuses the line, and never assembles a different one.
#[test]
fn a_line_with_a_quote_before_the_marker_is_not_cut() {
    let semi = "Lstr: .ascii \"a;b\"";
    let slashes = "Lstr: .ascii \"a//b\"";
    assert_eq!(lines(semi).collect::<Vec<_>>(), vec![semi]);
    assert_eq!(lines(slashes).collect::<Vec<_>>(), vec![slashes]);
    // A string followed by a real comment is kept whole too (the safe direction).
    let commented = "Lstr: .ascii \"ab\" ; note";
    assert_eq!(lines(commented).collect::<Vec<_>>(), vec![commented]);
    // Character literals followed by a comment still lose only the comment.
    assert_eq!(lines("cmp w9, #';'   ; semicolon").collect::<Vec<_>>(), vec!["cmp w9, #';'"]);
    assert_eq!(lines("cmp w9, #'/'   // slash").collect::<Vec<_>>(), vec!["cmp w9, #'/'"]);
    assert_eq!(lines("cmp w9, #'/'   ; slash").collect::<Vec<_>>(), vec!["cmp w9, #'/'"]);
    // The whole listing is refused, never assembled into something else.
    for line in [semi, slashes, commented] {
        let listing = format!(".globl _f\n_f:\n    ret\n.data\n{line}\n");
        assert!(assemble(&listing).is_err(), "refused so the system assembler decides: {line}");
    }
}

/// A `.comm` symbol is an undefined external carrying its size and alignment, the way `as` writes
/// it, not a symbol defined in a zero-fill section.
#[test]
fn common_symbols_are_undefined_externals_with_size_and_alignment() {
    let object = assemble(".globl _f\n_f:\n    ret\n.comm _c, 24, 3\n").expect("assembles");
    assert!(!object.windows(8).any(|window| window == b"__common"), "no __common section");
}

/// A planted `empty.s` symlink in the probe directory is never followed: the probe reports no
/// version and the symlink's target keeps its content.
#[test]
fn version_probe_refuses_a_planted_source_symlink() {
    use std::os::unix::fs::symlink;

    let attacker = crate::linker::archive_dedup::create_private_dir("elephc-version-probe-test-")
        .expect("a scratch directory");
    let sentinel = attacker.join("sentinel");
    std::fs::write(&sentinel, b"precious").unwrap();
    let planted = attacker.join("probe");
    std::fs::create_dir(&planted).unwrap();
    symlink(&sentinel, planted.join("empty.s")).unwrap();

    // The would-be directory already exists and holds the symlink, as if pre-created by
    // another user at a predictable path.
    let result = read_build_version_in(&|| Some(planted.clone()));

    assert_eq!(result, None, "a probe that cannot create its source reports no version");
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"precious", "the symlink target is untouched");
    let _ = std::fs::remove_dir_all(&attacker);
}

/// The production probe directory is fresh, owner-only and not derived from the process id, so
/// it cannot be pre-created at a predictable path, and it is removed after the probe.
#[test]
fn version_probe_directory_is_private_unpredictable_and_removed() {
    use std::os::unix::fs::PermissionsExt;

    let seen = std::cell::RefCell::new(Vec::new());
    let _ = read_build_version_in(&|| {
        let dir = crate::linker::archive_dedup::create_private_dir("elephc-inhouse-version-")?;
        let mode = std::fs::metadata(&dir).ok()?.permissions().mode() & 0o777;
        seen.borrow_mut().push((dir.clone(), mode));
        Some(dir)
    });
    let seen = seen.into_inner();
    assert_eq!(seen.len(), 1);
    let (dir, mode) = &seen[0];
    assert_eq!(*mode, 0o700, "the probe directory is owner-only");
    assert!(
        !dir.to_string_lossy().ends_with(&format!("elephc-inhouse-version-{}", std::process::id())),
        "the name must not be the old predictable pid-derived one: {dir:?}"
    );
    assert!(!dir.exists(), "the probe removes its directory");
}

}

mod bundles__bundles__tests {
//! Purpose:
//! End-to-end tests of bridge bundles without a network: pack fake archives, index them, serve
//! them from a `file://` mirror, install, reuse, refuse tampering and other builds, prune.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (`bundles::tests::`).
//!
//! Key details:
//! - Archives are small placeholder files: bundles carry files, they never inspect them.
//! - Every test owns a scratch directory under the system temporary directory and removes it.

use crate::linker::inhouse::read_build_version_in;
use elephc_core::platform::Target;
use std::fs;
use std::path::{Path, PathBuf};

use crate::bundles::index::ReleaseIndex;
use crate::bundles::*;

/// A scratch directory unique to one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("elephc_bundles_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch");
    dir
}

/// Writes a placeholder for every archive `target`'s bundle carries into `dir`.
fn fake_archives(dir: &Path, target: Target) {
    fs::create_dir_all(dir).expect("create archive dir");
    for file in expected_archives(target) {
        fs::write(dir.join(&file), format!("!<arch>\n{file}\n")).expect("write archive");
    }
}

/// Packs the bundles of `targets` into `mirror` and writes the release index there.
fn publish(root: &Path, mirror: &Path, targets: &[Target]) -> Vec<PathBuf> {
    let notices = root.join("notices-src");
    fs::create_dir_all(notices.join("data")).expect("create notices");
    fs::write(notices.join("NOTICE.md"), "notice\n").expect("write notice");
    fs::write(notices.join("data").join("LICENSE"), "license\n").expect("write license");
    let mut bundles = Vec::new();
    for target in targets {
        let archives = root.join(format!("archives-{}", target.as_str()));
        fake_archives(&archives, *target);
        let packed = pack::pack(*target, &archives, &[("mbstring".to_string(), notices.clone())], mirror)
            .expect("pack");
        bundles.push(packed.bundle);
    }
    let (index, sums) = ReleaseIndex::from_bundles(&bundles).expect("index");
    fs::write(mirror.join(index_file_name()), index.to_json()).expect("write index");
    fs::write(mirror.join(sums_file_name()), sums).expect("write sums");
    bundles
}

/// Settings that install into `cache` from the `file://` mirror at `mirror`.
fn settings(cache: &Path, mirror: &Path) -> BundleSettings {
    BundleSettings {
        cache_root: cache.to_path_buf(),
        base_url: format!("file://{}", mirror.display()),
        offline: false,
    }
}

/// A bundle is packed deterministically, installed from the mirror with every archive and
/// notice, found again without a download, and reported by `installed_lib_dir`.
#[test]
fn bundles_install_from_a_mirror_and_are_reused() {
    let root = scratch("install");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    let ios = Target::parse("ios-arm64").expect("target");
    let bundles = publish(&root, &mirror, &[linux, ios]);
    let first = fs::read(&bundles[0]).expect("read bundle");
    publish(&root, &mirror, &[linux, ios]);
    assert_eq!(fs::read(&bundles[0]).expect("reread bundle"), first, "packing is deterministic");

    let cache = root.join("cache");
    let settings = settings(&cache, &mirror);
    assert_eq!(installed_lib_dir(linux, &settings), None);
    let lib = ensure(linux, &settings).expect("install linux bundle");
    for file in expected_archives(linux) {
        assert!(lib.join(&file).is_file(), "{file} installed");
    }
    assert!(lib.parent().expect("bundle dir").join("notices/mbstring/data/LICENSE").is_file());
    assert_eq!(installed_lib_dir(linux, &settings), Some(lib.clone()));

    // A second lookup never touches the mirror.
    fs::remove_dir_all(&mirror).expect("remove mirror");
    assert_eq!(ensure(linux, &settings).expect("reuse"), lib);
    let _ = fs::remove_dir_all(&root);
}

/// Offline settings fail with the fetch command as recovery; a target the release does not
/// publish is unavailable.
#[test]
fn offline_and_unpublished_targets_are_reported() {
    let root = scratch("offline");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    publish(&root, &mirror, &[linux]);
    let mut offline = settings(&root.join("cache"), &mirror);
    offline.offline = true;
    let error = ensure(linux, &offline).expect_err("not cached");
    assert_eq!(error.kind, BundleErrorKind::NotCached);
    assert_eq!(error.recovery.as_deref(), Some("elephc bridges fetch --target linux-x86_64"));
    let macos = Target::parse("macos-aarch64").expect("target");
    let error = ensure(macos, &settings(&root.join("cache"), &mirror)).expect_err("unpublished");
    assert_eq!(error.kind, BundleErrorKind::Unavailable);
    let _ = fs::remove_dir_all(&root);
}

/// A bundle that does not match the index, or an index from another compiler build, is
/// refused and nothing is installed.
#[test]
fn tampered_bundles_and_other_builds_are_refused() {
    let root = scratch("tamper");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    let bundles = publish(&root, &mirror, &[linux]);
    let mut bytes = fs::read(&bundles[0]).expect("read bundle");
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&bundles[0], &bytes).expect("tamper");
    let settings = settings(&root.join("cache"), &mirror);
    let error = ensure(linux, &settings).expect_err("tampered");
    assert_eq!(error.kind, BundleErrorKind::Corrupt, "{error}");
    assert_eq!(installed_lib_dir(linux, &settings), None);

    let index_path = mirror.join(index_file_name());
    let mut index = ReleaseIndex::parse(&fs::read(&index_path).expect("read index")).expect("parse");
    index.compiler_build_id = "0".repeat(16);
    fs::write(&index_path, index.to_json()).expect("write index");
    let error = ensure(linux, &settings).expect_err("another build");
    assert_eq!(error.kind, BundleErrorKind::Mismatch);
    assert!(error.message.contains("other sources"), "{error}");
    let _ = fs::remove_dir_all(&root);
}

/// Packing fails, naming them, when archives the target needs are missing.
#[test]
fn packing_requires_every_archive_of_the_target() {
    let root = scratch("pack_missing");
    let linux = Target::parse("linux-x86_64").expect("target");
    let archives = root.join("archives");
    fake_archives(&archives, linux);
    fs::remove_file(archives.join("libelephc_crypto.a")).expect("remove crypto");
    let error = pack::pack(linux, &archives, &[], &root.join("out")).expect_err("missing archive");
    assert!(error.message.contains("libelephc_crypto.a"), "{error}");
    let _ = fs::remove_dir_all(&root);
}

/// Prune removes other versions, downloads and staging leftovers, and keeps this version.
#[test]
fn prune_keeps_only_this_version() {
    let root = scratch("prune");
    let cache = root.join("cache");
    let current = cache.join(format!("v{}", version()));
    fs::create_dir_all(current.join("linux-x86_64")).expect("current");
    fs::create_dir_all(current.join(".staging-linux-x86_64-1")).expect("staging");
    fs::create_dir_all(cache.join("v0.0.1").join("linux-x86_64")).expect("old");
    fs::create_dir_all(cache.join("downloads")).expect("downloads");
    let settings = settings(&cache, &root);
    let removed = prune(&settings).expect("prune");
    assert_eq!(removed.len(), 3, "{removed:?}");
    assert!(current.join("linux-x86_64").is_dir());
    assert!(!cache.join("v0.0.1").exists());
    let _ = fs::remove_dir_all(&root);
}

/// Prune in a cache root shared with other programs removes only its own directories: an
/// entry that merely starts with `v`, a file named like a version and a dot file inside the
/// current version survive, and none of them aborts the prune.
#[test]
fn prune_leaves_entries_it_did_not_create() {
    let root = scratch("prune_shared");
    let cache = root.join("cache");
    let current = cache.join(format!("v{}", version()));
    fs::create_dir_all(current.join(".staging-linux-x86_64-1")).expect("staging");
    fs::write(current.join(".DS_Store"), b"finder").expect("dot file");
    fs::create_dir_all(cache.join("v0.0.1")).expect("old version");
    fs::create_dir_all(cache.join("vim").join("pack")).expect("vim");
    fs::create_dir_all(cache.join("vscode-cpptools")).expect("vscode");
    fs::write(cache.join("v9.9.9"), b"a file").expect("version-named file");
    fs::write(cache.join("versions.txt"), b"a file").expect("v file");
    let settings = settings(&cache, &root);
    let removed = prune(&settings).expect("prune");
    assert_eq!(removed.len(), 2, "{removed:?}");
    assert!(!cache.join("v0.0.1").exists() && !current.join(".staging-linux-x86_64-1").exists());
    assert!(cache.join("vim").join("pack").is_dir() && cache.join("vscode-cpptools").is_dir());
    assert!(cache.join("v9.9.9").is_file() && cache.join("versions.txt").is_file());
    assert!(current.join(".DS_Store").is_file());
    let _ = fs::remove_dir_all(&root);
}

/// Version directory names are `v` and a `major.minor.patch` version with an optional
/// pre-release or build suffix, and nothing else.
#[test]
fn version_directory_names_need_a_full_version() {
    for name in ["v0.21.0", "v1.0.0-rc.1", "v2.3.4+build.5"] {
        assert!(fetch::is_version_directory_name(name), "{name}");
    }
    for name in ["v", "vim", "vscode-1.2.3", "v1.2", "v1..3", "v1.2.3/..", "0.21.0", "v1.2.3 x"] {
        assert!(!fetch::is_version_directory_name(name), "{name}");
    }
}

/// An embedded index that does not parse is an error naming the embedded index, so the
/// compiler never falls back to a downloaded index; an empty embedding means none.
#[test]
fn unusable_embedded_index_is_an_error() {
    assert!(index::embedded_from("").expect("empty").is_none());
    assert!(index::embedded_from("  \n").expect("blank").is_none());
    for text in ["{", "{\"format\": 1}", "[]"] {
        let error = index::embedded_from(text).expect_err("not an index");
        assert!(error.message.contains("embedded in this compiler"), "{error}");
    }
}

/// Prune leaves a cache alone while an installation in another process holds it, and cleans
/// it once the installation is over.
#[test]
fn prune_waits_for_installations_in_progress() {
    let root = scratch("prune_busy");
    let cache = root.join("cache");
    let staging = cache.join(format!("v{}", version())).join(".staging-linux-x86_64-1");
    fs::create_dir_all(&staging).expect("staging");
    fs::create_dir_all(cache.join("downloads")).expect("downloads");
    let settings = settings(&cache, &root);
    let installing = fetch::cache_lock(&settings, false, std::time::Duration::from_secs(5)).expect("installation lock");
    let error = fetch::prune_within(&settings, std::time::Duration::from_millis(200)).expect_err("the cache is busy");
    assert!(error.message.contains("busy"), "{error}");
    assert!(staging.is_dir() && cache.join("downloads").is_dir(), "nothing is removed while busy");
    drop(installing);
    let removed = fetch::prune_within(&settings, std::time::Duration::from_millis(200)).expect("prune");
    assert_eq!(removed.len(), 2, "{removed:?}");
    let _ = fs::remove_dir_all(&root);
}

/// An index whose entry names anything but the bundle's own file is refused before the name
/// reaches a path or a URL.
#[test]
fn index_entries_must_name_the_bundle_file() {
    let root = scratch("index_names");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    publish(&root, &mirror, &[linux]);
    let index_path = mirror.join(index_file_name());
    let original = ReleaseIndex::parse(&fs::read(&index_path).expect("read index")).expect("parse");
    let outside = root.join("outside.tar.gz");
    for file in ["../../outside.tar.gz".to_string(), outside.display().to_string()] {
        let mut index = original.clone();
        index.bundles.get_mut("linux-x86_64").expect("linux entry").file = file.clone();
        fs::write(&index_path, index.to_json()).expect("write index");
        let settings = settings(&root.join("cache"), &mirror);
        let error = ensure(linux, &settings).expect_err("a path in the index");
        assert_eq!(error.kind, BundleErrorKind::Corrupt, "{file}: {error}");
        assert!(!outside.exists(), "{file} wrote outside the cache");
    }
    let _ = fs::remove_dir_all(&root);
}

}
