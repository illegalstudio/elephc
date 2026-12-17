//! Purpose:
//! Regression tests for the aggregate runtime-emission surface and its target-specific assembly invariants.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Exercises feature gating, cross-target symbol coverage, and macOS dead-strip label ownership.

use super::*;
use crate::codegen_support::platform::{AppleVariant, Arch, Platform, Target};
use crate::codegen_support::runtime::{arrays, buffers, pointers};

/// Full and native-only eval runtimes define scope APIs once and gate every Rust scope dependency.
#[test]
fn eval_scope_exports_are_unique_and_native_fragments_do_not_require_rust() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        for bridge in [false, true] {
            let mut emitter = Emitter::new(target);
            emit_runtime(&mut emitter, RuntimeFeatures {
                eval_scope: true,
                eval_bridge: bridge,
                ..RuntimeFeatures::none()
            });
            let asm = emitter.output();
            for entry in ["__elephc_eval_scope_free", "__elephc_eval_scope_set"] {
                let label = format!("{}:", target.extern_symbol(entry));
                assert_eq!(asm.lines().filter(|line| *line == label).count(), 1,
                    "{name}, bridge={bridge}: duplicate or missing {entry}");
            }
            for entry in ["__elephc_eval_scope_free_v2", "__elephc_eval_scope_set_v2", "__elephc_eval_scope_unset_v2", "__elephc_eval_context_free_v2"] {
                assert_eq!(asm.contains(&target.extern_symbol(entry)), bridge,
                    "{name}, bridge={bridge}: wrong dependency on {entry}");
            }
        }
    }
}

/// Independently discovered clone and handler dependencies emit their native helper families.
#[test]
fn generated_wrapper_dependencies_emit_native_runtime_helpers() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures {
            handler_state: true,
            object_clone: true,
            ..RuntimeFeatures::none()
        });
        let asm = emitter.output();
        for symbol in [
            "__rt_object_clone_shallow_boxed",
            "__rt_core_error_handler_pop",
            "__rt_core_exception_handler_pop",
        ] {
            assert!(
                asm.contains(&format!("{symbol}:")),
                "{name}: generated-wrapper runtime is missing {symbol}"
            );
        }
        assert!(
            !asm.contains("__elephc_eval_value_object_clone_shallow"),
            "{name}: native wrapper dependencies must not emit eval bridge exports"
        );
    }
}

/// Verifies that AArch64 runtime emits fiber routines.
#[test]
fn test_aarch64_runtime_emits_fiber_routines() {
    let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
    emit_runtime(&mut emitter, RuntimeFeatures::all());
    let asm = emitter.output();

    for sym in [
        "__rt_fiber_alloc_stack",
        "__rt_fiber_free_stack",
        "__rt_fiber_free_stack_untracked",
        "__rt_fiber_release_request_stacks",
        "__rt_fiber_switch",
        "__rt_fiber_entry",
        "__rt_fiber_construct",
        "__rt_fiber_start",
        "__rt_fiber_resume",
        "__rt_fiber_suspend",
        "__rt_fiber_throw",
        "__rt_fiber_get_current",
        "__rt_fiber_get_return",
        "__rt_fiber_state_eq",
    ] {
        assert!(
            asm.contains(&format!(".globl {}\n", sym)),
            "fiber runtime missing global symbol {}",
            sym
        );
    }
}

/// Verifies optional regex helpers are omitted when the program does not reference them.
#[test]
fn test_runtime_can_omit_regex_helpers() {
    let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
    emit_runtime(&mut emitter, RuntimeFeatures::none());
    let asm = emitter.output();

    assert!(!asm.contains("__rt_preg_match:"));
    assert!(!asm.contains("__rt_preg_replace:"));
    assert!(!asm.contains("__rt_preg_split:"));
}

/// Verifies `addcslashes()` only pays for its helper when lowered code or the descriptor
/// invoker can reference it.
#[test]
fn test_runtime_can_gate_addcslashes_helper() {
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let mut omitted = Emitter::new(target);
        emit_runtime(&mut omitted, RuntimeFeatures::none());
        assert!(!omitted.output().contains("__rt_addcslashes:"), "{target:?}");

        let mut included = Emitter::new(target);
        emit_runtime(
            &mut included,
            RuntimeFeatures {
                addcslashes: true,
                ..RuntimeFeatures::none()
            },
        );
        assert!(included.output().contains("__rt_addcslashes:"), "{target:?}");
    }
}

/// Verifies the native UTF-8 case helpers are emitted only for programs that map case
/// without the mbstring bridge.
#[test]
fn test_runtime_can_gate_mb_case_helpers() {
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let mut omitted = Emitter::new(target);
        emit_runtime(&mut omitted, RuntimeFeatures::none());
        let omitted = omitted.output();
        assert!(!omitted.contains("__rt_mb_case_utf8:"), "{target:?}");
        assert!(!omitted.contains("__rt_mb_stripos_utf8:"), "{target:?}");

        let mut included = Emitter::new(target);
        emit_runtime(
            &mut included,
            RuntimeFeatures {
                mb_case: true,
                ..RuntimeFeatures::none()
            },
        );
        let included = included.output();
        assert!(included.contains("__rt_mb_case_utf8:"), "{target:?}");
        assert!(included.contains("__rt_mb_stripos_utf8:"), "{target:?}");
    }
}

/// Verifies the shared mbstring helper is omitted when neither AOT nor eval requires it.
#[test]
fn test_runtime_can_gate_mbstring_helpers() {
    let target = Target::new(Platform::MacOS, Arch::AArch64);
    let mut omitted = Emitter::new(target);
    emit_runtime(&mut omitted, RuntimeFeatures::none());
    assert!(!omitted.output().contains("__rt_mbstring_native:"));

    let mut included = Emitter::new(target);
    emit_runtime(
        &mut included,
        RuntimeFeatures {
            mbstring: true,
            ..RuntimeFeatures::none()
        },
    );
    assert!(included.output().contains("__rt_mbstring_native:"));
}

/// Verifies that Linux x86_64 uses the shared runtime surface.
#[test]
fn test_linux_x86_64_runtime_uses_shared_surface() {
    let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
    emit_runtime(&mut emitter, RuntimeFeatures::all());
    let asm = emitter.output();

    for sym in [
        "__rt_hash_count",
        "__rt_gc_note_child_ref",
        "__rt_incref",
        "__rt_decref_array",
        "__rt_json_encode_assoc",
        "__rt_preg_match",
        "__rt_fiber_alloc_stack",
        "__rt_resource_id_of",
        "__rt_object_handle_acquire",
        "__rt_report_uncaught_exception",
        "__rt_function_exists_lookup",
        "__rt_hash_flip",
        "__rt_var_dump_object",
    ] {
        assert!(
            asm.contains(&format!(".globl {}\n", sym)),
            "linux x86_64 shared runtime missing global symbol {}",
            sym
        );
    }
}

/// AOT ReflectionClass source-file lookup has matching AArch64 and x86_64 runtime bridges.
#[test]
fn reflection_class_source_file_bridge_is_emitted_for_both_architectures() {
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();
        assert!(asm.contains("__elephc_eval_reflection_class_source_file"));
    }
}

/// Every process-fatal buffer, pointer-null, and container-capacity helper named by
/// cdylib safety review must unwind an active boundary on all supported targets.
#[test]
fn test_remaining_runtime_fatals_escape_cdylib_boundaries() {
    let fatal_emitters: [(&str, fn(&mut Emitter)); 7] = [
        ("buffer bounds", buffers::emit_buffer_bounds_fail),
        ("buffer allocation size", buffers::emit_buffer_new),
        ("buffer registry exhaustion", buffers::emit_buffer_registry_fail),
        ("buffer use-after-free", buffers::emit_buffer_use_after_free),
        ("pointer null", pointers::emit_ptr_check_nonnull),
        ("array capacity", arrays::emit_array_new),
        ("hash capacity", arrays::emit_hash_new),
    ];
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        for (name, emit) in fatal_emitters {
            let mut emitter = Emitter::new_cdylib(target);
            emit(&mut emitter);
            let asm = emitter.output();
            assert!(
                asm.contains(crate::codegen_support::cdylib::BOUNDARY_ACTIVE),
                "{name} omits the active-boundary check on {target:?}:\n{asm}"
            );
            assert!(
                asm.contains(crate::codegen_support::cdylib::BOUNDARY_STATUS),
                "{name} omits runtime-failure status on {target:?}:\n{asm}"
            );
            assert!(
                asm.contains("__rt_throw_current"),
                "{name} cannot unwind to the host boundary on {target:?}:\n{asm}"
            );
        }
    }
}

/// Verifies PDO Tier-D callback adapters are emitted under `pdo_udf` on both targets.
#[test]
fn test_runtime_emits_pdo_call_collation_when_pdo_udf() {
    for (platform, arch) in [
        (Platform::MacOS, Arch::AArch64),
        (Platform::Linux, Arch::X86_64),
    ] {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();
        for sym in [
            "__rt_pdo_call_collation",
            "__rt_pdo_call_scalar",
            "__rt_pdo_call_agg_step",
            "__rt_pdo_call_agg_final",
        ] {
            assert!(
                asm.contains(&format!(".globl {}\n", sym)),
                "pdo_udf runtime missing {} for {:?}/{:?}",
                sym,
                platform,
                arch
            );
        }
    }
}

/// Verifies PDO Tier-D adapters are omitted when `pdo_udf` is not requested.
#[test]
fn test_runtime_omits_pdo_call_collation_without_pdo_udf() {
    let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
    emit_runtime(&mut emitter, RuntimeFeatures::none());
    let asm = emitter.output();
    assert!(!asm.contains("__rt_pdo_call_collation:"));
    assert!(!asm.contains(".globl __rt_pdo_call_collation\n"));
    assert!(!asm.contains("__rt_pdo_call_scalar:"));
    assert!(!asm.contains(".globl __rt_pdo_call_scalar\n"));
    assert!(!asm.contains(".globl __rt_pdo_call_agg_step\n"));
    assert!(!asm.contains(".globl __rt_pdo_call_agg_final\n"));
}

/// Verifies the full macOS AArch64 runtime still assembles once per-symbol
/// dead stripping is enabled. The real codegen path renames internal labels
/// to `L`-locals and appends a `.subsections_via_symbols` footer; under that
/// mode the Mach-O assembler rejects any conditional branch whose target is
/// another atom (another helper) or a non-local label. Assembling the
/// all-features runtime catches every such cross-helper conditional branch
/// at build time rather than letting it slip into a miscompiled binary.
#[test]
#[cfg(target_os = "macos")]
fn test_macos_dead_strip_runtime_assembles() {
    // Use the real runtime generation path (pic = false → macOS executable),
    // so the assembly is exactly what is linked, including label localization.
    let asm = crate::codegen_support::generate_runtime_with_features_pic(
        8 * 1024 * 1024,
        Target::new(Platform::MacOS, Arch::AArch64),
        RuntimeFeatures::all(),
        false,
    );

    let dir = std::env::temp_dir().join(format!(
        "elephc_deadstrip_asm_{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let asm_path = dir.join("runtime.s");
    let obj_path = dir.join("runtime.o");
    std::fs::write(&asm_path, &asm).expect("write asm");

    let output = std::process::Command::new("as")
        .args(["-arch", "arm64", "-o"])
        .arg(&obj_path)
        .arg(&asm_path)
        .output()
        .expect("run as");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "macOS dead-strip runtime failed to assemble:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Guards the atom invariant the assemble-only test cannot see: under macOS
/// `-dead_strip` an internal helper label is renamed to an `L`-local, which
/// is not a symbol, so a reference to it from *another* atom (helper) is not
/// a relocation the linker can follow. The target atom is then stripped even
/// though a live atom still branches into it, miscompiling silently — this is
/// the bug that made `foreach` over an associative array crash in
/// `__rt_mixed_unbox`. A cross-helper helper must instead use `label_shared`
/// (`.alt_entry`) so it stays a real symbol inside its atom.
///
/// This parses the real dead-strip runtime and asserts every `L__rt_*`
/// reference resolves within its defining atom. `.alt_entry` labels stay bare
/// (not `L`-localized) so they are correctly excluded; numeric local labels
/// never start an atom and are ignored.
#[test]
fn test_macos_dead_strip_no_cross_atom_internal_refs() {
    let asm = crate::codegen_support::generate_runtime_with_features_pic(
        8 * 1024 * 1024,
        Target::new(Platform::MacOS, Arch::AArch64),
        RuntimeFeatures::all(),
        false,
    );

    // A token is an internal helper label iff it is an `L`-localized `__rt_*`
    // name (what `label()` produces under dead stripping). `.alt_entry`
    // helpers stay bare `__rt_*`, so they never match here.
    /// Returns whether an assembly token names a dead-strip-local runtime helper.
    fn is_internal(tok: &str) -> bool {
        tok.starts_with("L__rt_")
    }
    // True when `s` is a bare label definition body (no whitespace, label
    // characters only, not purely numeric → not an assembler-local `N:`).
    /// Returns whether a token can be a non-numeric assembly label definition.
    fn is_label_name(s: &str) -> bool {
        !s.is_empty()
            && !s.bytes().all(|b| b.is_ascii_digit())
            && s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.'))
    }

    let mut current_atom: &str = "<root>";
    let mut prev_alt_entry: Option<&str> = None;
    let mut owner: crate::fast_hash::FastMap<&str, &str> = crate::fast_hash::FastMap::default();
    let mut refs: Vec<(&str, &str)> = Vec::new();

    for raw in asm.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line.strip_prefix(".alt_entry ") {
            prev_alt_entry = Some(rest.trim());
            continue;
        }
        // Label definition: a single `name:` token on the line.
        if let Some(name) = line.strip_suffix(':') {
            if is_label_name(name) {
                if is_internal(name) {
                    owner.insert(name, current_atom);
                } else if prev_alt_entry != Some(name) {
                    // A real global symbol starts a new atom; an `.alt_entry`
                    // label stays inside the current atom (not a boundary).
                    current_atom = name;
                }
            }
            prev_alt_entry = None;
            continue;
        }
        prev_alt_entry = None;
        // Reference scan: collect `L__rt_*` tokens used as operands.
        for tok in line
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.')))
        {
            if is_internal(tok) {
                refs.push((current_atom, tok));
            }
        }
    }

    let mut violations: Vec<String> = refs
        .iter()
        .filter_map(|(atom, tok)| match owner.get(tok) {
            Some(def_atom) if def_atom != atom => {
                Some(format!("{tok} defined in {def_atom} but referenced from {atom}"))
            }
            _ => None,
        })
        .collect();
    violations.sort();
    violations.dedup();
    assert!(
        violations.is_empty(),
        "cross-atom references to internal `__rt_*` labels would be stripped \
         under -dead_strip (use label_shared/.alt_entry for cross-helper \
         targets):\n{}",
        violations.join("\n")
    );
}

/// Guards the third dead-strip atom invariant: a `.globl` label must never be reached by
/// FALLING THROUGH from the instruction above it.
///
/// `label_global` starts a new linker atom on macOS (`.subsections_via_symbols`) and a new
/// `.text.<name>` section on Linux, so the code above a global label and the code at it are
/// separately collectable units the linker may drop or reorder. Fall-through between them is
/// only ever correct by accident of layout: `-dead_strip` collects the second unit whenever
/// nothing branches to it by name, and the first then runs straight into whatever the linker
/// placed next. That is exactly how `__rt_object_to_foreach_array` — two argument-setting
/// stubs falling into a shared body — turned `foreach ($this as ...)` into a null argument
/// plus a stray byte on stdout, in the shipped compiler and not only in the test harness,
/// whose linker call omits `-dead_strip`.
///
/// Every global label must therefore be preceded by an unconditional transfer. Assembler
/// directives end the check: data payloads and section switches are not fall-through paths.
#[test]
fn test_runtime_global_labels_are_never_reached_by_fallthrough() {
    // An exit syscall never returns, so it terminates a helper as surely as `ret`; every
    // other syscall (`write`, `read`, …) does return and must not be mistaken for one.
    for (platform, arch, terminators, syscall, exit_selectors) in [
        // macOS x86_64 has no runtime emission yet (see `Emitter::bl_c`), so the second
        // target exercises the x86 emitters through the Linux backend instead.
        (
            Platform::MacOS,
            Arch::AArch64,
            &["b", "br", "ret", "brk", "hlt"][..],
            "svc",
            &["mov x16, #1"][..],
        ),
        (
            Platform::Linux,
            Arch::X86_64,
            &["jmp", "ret", "ud2", "hlt"][..],
            "syscall",
            &["mov eax, 60", "mov eax, 231", "mov rax, 60", "mov rax, 231"][..],
        ),
    ] {
        let asm = crate::codegen_support::generate_runtime_with_features_pic(
            8 * 1024 * 1024,
            Target::new(platform, arch),
            RuntimeFeatures::all(),
            false,
        );

        // `.globl NAME` always immediately precedes `NAME:`; `.alt_entry NAME` marks a label
        // that deliberately stays inside the current atom, so falling into it is correct.
        let mut declared_global: Option<&str> = None;
        let mut alt_entry: Option<&str> = None;
        let mut terminated = true;
        let mut exit_pending = false;
        let mut last_code = "<start of file>";
        let mut violations: Vec<String> = Vec::new();

        for raw in asm.lines() {
            let line = raw.trim();
            // Comment syntax is per-assembler: `;` on Darwin, `#` on GNU as.
            if line.is_empty()
                || line.starts_with("//")
                || line.starts_with(';')
                || line.starts_with('#')
            {
                continue;
            }
            if let Some(rest) = line.strip_prefix(".globl ") {
                declared_global = Some(rest.trim());
                continue;
            }
            if let Some(rest) = line.strip_prefix(".alt_entry ") {
                alt_entry = Some(rest.trim());
                continue;
            }
            // `label_global` itself emits the Linux `.section .text.<name>` / `.type` pair, and
            // alignment padding is still fall-through, so none of these ends a run of code.
            if line.starts_with(".type ")
                || line.starts_with(".section .text.")
                || line.starts_with(".p2align")
                || line.starts_with(".balign")
                || line.starts_with(".align")
            {
                continue;
            }
            if let Some(name) = line
                .strip_suffix(':')
                .filter(|name| !name.contains(char::is_whitespace))
            {
                if declared_global == Some(name) && alt_entry != Some(name) && !terminated {
                    violations.push(format!("{name}   <- falls in from `{last_code}`"));
                }
                declared_global = None;
                alt_entry = None;
                terminated = true;
                continue;
            }
            declared_global = None;
            alt_entry = None;
            if line.starts_with('.') {
                terminated = true;
                continue;
            }
            // An instruction's mnemonic is everything before its first operand; the emitter
            // appends `;` comments after the operands, never before them.
            let body = line.split(';').next().unwrap_or_default().trim();
            let mnemonic = body.split([' ', '\t']).next().unwrap_or_default();
            terminated = terminators.contains(&mnemonic)
                || (mnemonic == syscall && exit_pending);
            exit_pending = exit_selectors.contains(&body);
            last_code = body;
        }

        violations.sort();
        violations.dedup();
        assert!(
            violations.is_empty(),
            "{arch:?}: these global labels are entered by fall-through, so `-dead_strip` \
             (macOS) or `--gc-sections` (Linux) can collect them out from under their \
             predecessor — branch to them explicitly, or use label_shared/.alt_entry:\n{}",
            violations.join("\n")
        );
    }
}


/// `__rt_hash_slice` is emitted for EVERY supported target, and walks the source through the
/// insertion-order iterator rather than addressing it by key.
///
/// The helper exists because `array_slice()`'s `$offset`/`$length` count POSITIONS, which a hash
/// cannot answer without a walk (issue #683). The executable codegen shards run on
/// `macos-aarch64`, `linux-aarch64` and `linux-x86_64`; the two iOS targets are covered by
/// emission tests like this one, so a helper that silently stopped being emitted on one of them
/// would otherwise only surface as a wrong answer on a device.
///
/// The two calls asserted inside the body are the ones that make it a hash slice rather than a
/// clone: `__rt_hash_iter_next` is what gives positions their meaning, and `__rt_hash_new` is
/// what makes the result a table of its own instead of a view into the source.
#[test]
fn test_hash_slice_is_emitted_for_every_supported_target() {
    let targets = [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ];

    for target in targets {
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();

        assert!(
            asm.contains(".globl __rt_hash_slice\n"),
            "{} did not emit __rt_hash_slice",
            target.as_str()
        );

        // The helper's own body: from its global directive to the next helper's.
        let start = asm
            .find(".globl __rt_hash_slice\n")
            .unwrap_or_else(|| panic!("{}: no __rt_hash_slice body", target.as_str()));
        let rest = &asm[start + ".globl __rt_hash_slice\n".len()..];
        let body = rest.find(".globl ").map_or(rest, |end| &rest[..end]);
        for callee in ["__rt_hash_iter_next", "__rt_hash_new", "__rt_hash_insert_owned"] {
            assert!(
                body.contains(callee),
                "{} must reach {callee} from __rt_hash_slice",
                target.as_str()
            );
        }
    }
}


/// `__rt_array_slice_str` is emitted for EVERY supported target, with the 16-byte slot the
/// string layout needs.
///
/// The helper exists because an indexed `array<string>` stores 16-byte `{pointer, length}` slots
/// while the shared slice helpers copy 8 bytes per element (issue #675). The executable codegen
/// shards run on `macos-aarch64`, `linux-aarch64` and `linux-x86_64`; the two iOS targets are
/// covered by emission tests like this one, so a helper that silently stopped being emitted —
/// or that asked `__rt_array_new` for the wrong slot width on one of them — would otherwise only
/// surface as a wrong answer on a device.
///
/// The slot width is asserted rather than assumed because it is the one number that makes this
/// helper different from its 8-byte siblings: get it wrong and the copy still runs, reading half
/// of each pair.
#[test]
fn test_array_slice_str_is_emitted_for_every_supported_target() {
    let targets = [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ];

    for target in targets {
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();

        assert!(
            asm.contains(".globl __rt_array_slice_str\n"),
            "{} did not emit __rt_array_slice_str",
            target.as_str()
        );

        // The helper's own body: from its global directive to the next helper's.
        let start = asm
            .find(".globl __rt_array_slice_str\n")
            .unwrap_or_else(|| panic!("{}: no __rt_array_slice_str body", target.as_str()));
        let rest = &asm[start + ".globl __rt_array_slice_str\n".len()..];
        let body = rest.find(".globl ").map_or(rest, |end| &rest[..end]);
        let slot_request = match target.arch {
            Arch::AArch64 => "mov x1, #16",
            Arch::X86_64 => "mov rsi, 16",
        };
        assert!(
            body.contains(slot_request),
            "{} must allocate the slice destination with 16-byte string slots ({slot_request})",
            target.as_str()
        );
        assert!(
            body.contains("__rt_array_push_str"),
            "{} must copy through the persisting string append helper",
            target.as_str()
        );
    }
}

/// The incremental JSON and serialize encoders write through the growable `__rt_strbuf_*`
/// output buffer (which reserves room before every append and moves to the heap past the
/// scratch arena) and keep each target's instruction set out of the other target's output.
///
/// A misplaced instruction is not cosmetic: an x86 `mov rdi, ...` line inside the AArch64
/// runtime makes every program that uses `serialize()` fail to assemble, so this pins both the
/// buffer protocol and the target split for the three encoders that write incrementally.
#[test]
fn serialize_and_json_encoders_emit_the_capacity_guard_for_their_own_architecture() {
    for name in ["macos-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let aarch64 = name.contains("aarch64");
        let mut object = Emitter::new(target);
        crate::codegen_support::runtime::system::emit_json_encode_object(&mut object, false);
        let object = object.output();
        let mut array = Emitter::new(target);
        crate::codegen_support::runtime::system::emit_json_encode_array_dynamic(&mut array);
        let array = array.output();
        let mut serialize = Emitter::new(target);
        crate::codegen_support::runtime::system::emit_serialize(&mut serialize);
        let serialize = serialize.output();
        for (what, asm) in [("json object", object), ("json array", array), ("serialize", serialize)] {
            assert!(
                asm.contains("__rt_strbuf_"),
                "{name} {what}: encoder never goes through the growable output buffer"
            );
            if aarch64 {
                assert!(
                    !asm.contains("QWORD PTR") && !asm.contains("rbp"),
                    "{name} {what}: x86 instruction leaked into AArch64 output: {}",
                    asm.lines().find(|line| line.contains("QWORD PTR") || line.contains("rbp")).unwrap_or("")
                );
            } else {
                assert!(
                    !asm.contains(" x11") && !asm.contains("x29"),
                    "{name} {what}: AArch64 instruction leaked into x86_64 output"
                );
            }
        }
    }
}

/// The capacity guard and its fatal exit are emitted for every supported architecture.
#[test]
fn concat_headroom_guard_is_emitted_for_every_architecture() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();
        assert!(asm.contains("__rt_concat_headroom:"), "{name}: missing headroom guard");
        assert!(asm.contains("__rt_concat_overflow:"), "{name}: missing capacity fatal exit");
        assert!(asm.contains("_concat_overflow_msg"), "{name}: missing capacity diagnostic");
    }
}

/// The complete x86_64 runtime must cross-assemble after the growable string, C-string, and
/// callback-output changes. This catches Intel-syntax, register, and relocation mistakes that
/// the AArch64-only local executables cannot exercise.
#[test]
fn x86_64_runtime_cross_assembles() {
    let target = Target::parse("linux-x86_64").unwrap();
    // The all-features build covers every gated helper; the empty build covers the
    // fallback arms (notably the user-wrapper-disabled `__rt_fopen` path).
    for (label, features) in [
        ("all", RuntimeFeatures::all()),
        ("none", RuntimeFeatures::none()),
    ] {
        let mut emitter = Emitter::new(target);
        emitter.concat_capacity = 8 * 1024 * 1024;
        emitter.emit_text_prelude();
        emit_runtime(&mut emitter, features);
        let mut asm = emitter.output();
        asm.push('\n');
        asm.push_str(&crate::codegen_support::runtime::emit_runtime_data_fixed(
            8 * 1024 * 1024,
            target,
            crate::php_version::PhpVersion::Php85,
            features,
        ));
        // CI's linux-aarch64 runner does not install clang; the test still runs on
        // linux-x86_64 and macOS. Skip rather than turn a missing cross tool into a
        // failure that hides the runtime defects this test is meant to catch.
        let clang_available = std::process::Command::new("clang")
            .arg("--version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !clang_available {
            eprintln!("clang unavailable; skipping x86_64 runtime cross-assembly");
            return;
        }
        let dir = std::env::temp_dir().join(format!(
            "elephc-x86-asm-{}-{label}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("rt.s");
        let obj = dir.join("rt.o");
        std::fs::write(&src, asm).unwrap();
        let status = std::process::Command::new("clang")
            .args(["-target", "x86_64-unknown-linux-gnu", "-c"])
            .arg(&src)
            .arg("-o")
            .arg(&obj)
            .status()
            .expect("clang available");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            status.success(),
            "x86_64 runtime must cross-assemble with {label} features"
        );
    }
}

/// x86_64 heap-backed transient reservations must carry the full ELPH kind word.
#[test]
fn x86_heap_transient_stamps_use_the_full_heap_magic() {
    let target = Target::parse("linux-x86_64").unwrap();
    let asm = crate::codegen_support::generate_runtime_with_features(
        8_388_608,
        target,
        crate::codegen_support::RuntimeFeatures::all(),
    );
    let magic = crate::codegen_support::sentinels::x86_64_heap_kind_word(
        crate::codegen_support::sentinels::CONCAT_TEMP_HEAP_KIND,
    );
    for label in ["__rt_json_decode:", "__rt_grapheme_strrev:"] {
        let start = asm.find(label).unwrap_or_else(|| panic!("missing {label}"));
        let section = &asm[start..];
        assert!(
            section.contains(&format!("mov r8, {magic}")),
            "{label} must stamp the full x86_64 transient heap kind word"
        );
    }
}

/// `preg_match` capture rejects the removed `/e` modifier before PCRE2 compilation.
///
/// `__rt_preg_strip` marks `/e` with bit 30. The POSIX wrapper accepts that bit, so every
/// capture helper — including the iOS AArch64 emitters — must branch to the false sentinel
/// first. Count-only helpers reject the same bit.
#[test]
fn preg_match_capture_rejects_removed_e_modifier_before_compile() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(
            &mut emitter,
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            },
        );
        let asm = emitter.output();
        let (reject, fail_sentinel) = match target.arch {
            Arch::AArch64 => (
                "tbnz x3, #30, __rt_preg_match_capture_compile_fail",
                "mov x0, #-1",
            ),
            Arch::X86_64 => (
                "jc __rt_preg_match_capture_compile_fail_linux_x86_64",
                "mov rax, -1",
            ),
        };
        let body = helper_body(&asm, "__rt_preg_match_capture");
        let reject_at = body.find(reject).unwrap_or_else(|| {
            panic!("{name}: capture helper does not reject the /e marker ({reject})")
        });
        let compile_at = body.find("elephc_pcre2_v1_compile").unwrap_or_else(|| {
            panic!("{name}: capture helper does not compile")
        });
        assert!(
            reject_at < compile_at,
            "{name}: /e rejection must run before PCRE2 compilation"
        );
        assert!(
            body.contains(fail_sentinel),
            "{name}: capture failure must return the -1 false sentinel"
        );
        let count = helper_body(&asm, "__rt_preg_match");
        let count_reject = match target.arch {
            Arch::AArch64 => "tbnz x3, #30, __rt_preg_match_fail",
            Arch::X86_64 => "jc __rt_preg_match_fail_linux_x86_64",
        };
        assert!(
            count.contains(count_reject),
            "{name}: count-only preg_match must reject /e"
        );
    }
}

/// `__rt_preg_strip` records PHP's `/r` modifier as the shim's private
/// `PCRE2_EXTRA_CASELESS_RESTRICT` bit on every supported target.
#[test]
fn preg_strip_records_caseless_restrict_modifier() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(
            &mut emitter,
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            },
        );
        let asm = emitter.output();
        let body = helper_body(&asm, "__rt_preg_strip");
        let (compare, materialize, record) = match target.arch {
            Arch::AArch64 => ("cmp w9, #114", "mov x12, #0x80000", "orr x3, x3, x12"),
            Arch::X86_64 => ("cmp r8d, 114", "or rcx, 0x80000", "or rcx, 0x80000"),
        };
        assert!(
            body.contains(compare),
            "{name}: __rt_preg_strip does not inspect the /r modifier"
        );
        assert!(
            body.contains(materialize),
            "{name}: __rt_preg_strip does not materialize the /r compile flag"
        );
        assert!(
            body.contains(record),
            "{name}: __rt_preg_strip does not record PCRE2_EXTRA_CASELESS_RESTRICT"
        );
    }
}

/// Returns the text of one runtime helper, from its label through the next global symbol.
fn helper_body<'a>(asm: &'a str, name: &str) -> &'a str {
    let marker = format!("{name}:\n");
    let start = asm
        .find(&marker)
        .unwrap_or_else(|| panic!("missing helper {name}"));
    let rest = &asm[start + marker.len()..];
    rest.find(".globl ").map_or(rest, |end| &rest[..end])
}

/// Every target that emits the regex runtime defines `__rt_preg_rekey_named` once, and the
/// `preg_match_all()` capture helper calls it for SET_ORDER rows and the PATTERN_ORDER table.
#[test]
fn preg_match_all_capture_rekeys_named_groups_on_every_target() {
    for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures { regex: true, ..RuntimeFeatures::none() });
        let asm = emitter.output();
        let label = "__rt_preg_rekey_named:";
        assert_eq!(asm.lines().filter(|line| *line == label).count(), 1, "{name}: {label}");
        let calls = asm.lines().filter(|line| {
            let line = line.trim_start();
            (line.starts_with("bl ") || line.starts_with("call ")) && line.contains("__rt_preg_rekey_named")
        }).count();
        assert!(calls >= 2, "{name}: the capture helper calls the re-keyer for both orders ({calls})");
        // `(*MARK)` names: SET_ORDER rows box theirs, PATTERN_ORDER notes each match's.
        for helper in ["__rt_preg_mark_cell", "__rt_preg_mark_note"] {
            let defined = format!("{helper}:");
            assert_eq!(asm.lines().filter(|line| *line == defined).count(), 1, "{name}: {defined}");
            let called = asm.lines().any(|line| {
                let mut words = line.split_whitespace();
                matches!(words.next(), Some("bl" | "call")) && words.next() == Some(helper)
            });
            assert!(called, "{name}: {helper} is called");
        }
    }
}
