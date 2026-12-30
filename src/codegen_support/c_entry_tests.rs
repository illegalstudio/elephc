//! Purpose:
//! Emission tests for the host-ABI contract of library C entry points: on SysV x86_64 every
//! export wrapper and runtime-reaching lifecycle entry preserves rbx and r12-r15.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (`codegen_support::cdylib::c_entry_tests`).
//! - `codegen_support::runtime::sysv_call_alignment`, which walks the same fixture library.
//!
//! Key details:
//! - The x86_64 runtime uses r12-r15 as scratch without saving them, so a wrapper that does
//!   not preserve them hands a C host its registers back clobbered (`__rt_fread` through a
//!   stream filter was the measured case). The shim in front of each entry saves them before
//!   `_setjmp` and restores them after every `ret` of the wrapper body, longjmp paths included.
//! - AArch64 entries are deliberately left without a shim; that is asserted too.

use crate::codegen_support::cdylib::*;
use elephc_abi::emit::Emitter;
use elephc_core::exports::ExportedFunction;
use elephc_core::data_section::DataSection;
use elephc_core::platform::Arch;
use crate::codegen_support::platform::{Platform, Target};
use crate::span::Span;
use crate::types::{FunctionSig, PhpType};

/// The SysV callee-saved general registers the shim pushes, in push order.
const SAVED: [&str; 5] = ["rbx", "r12", "r13", "r14", "r15"];

/// Lifecycle entries that call into the runtime or a probe and therefore need the shim.
const LIFECYCLE_ENTRIES: [&str; 3] = ["elephc_init", "elephc_shutdown", "elephc_free"];

/// Runtime entries that Rust bridges call through `extern "C"` and that reach runtime code,
/// with the runtime helper each one may tail-jump into (the helper's `ret` lands in the shim).
///
/// The mbstring bridge's live-variable callbacks (`elephc-mbstring`) and the filter bridge's
/// PCRE2 match (`elephc-filter`). Of the other globals Rust declares as externs, the eval
/// bridge's keep their own shim (`__elephc_eval_*`), `__elephc_runtime_builtin_call_v1`
/// saves rbx and r12-r15 itself, and `__rt_filter_pcre2_compile_check` tail-jumps straight
/// into C. Not covered yet: the callback tables Rust reaches through function pointers
/// (`__rt_mbstring_*` host callbacks, `__rt_reference_validation_*` ops).
const RUST_CALLED_RUNTIME_ENTRIES: [(&str, &[&str]); 8] = [
    ("elephc_mbstring_variable_array_unique_v1", &["__rt_array_ensure_unique"]),
    ("elephc_mbstring_variable_hash_unique_v1", &["__rt_hash_ensure_unique"]),
    ("elephc_mbstring_variable_reference_new_v1", &["__rt_reference_cell_new"]),
    ("elephc_mbstring_variable_box_v1", &["__rt_mixed_from_value"]),
    ("elephc_mbstring_variable_clone_v1", &["__rt_mixed_clone"]),
    ("elephc_mbstring_variable_persist_v1", &["__rt_str_persist"]),
    ("elephc_mbstring_variable_release_v1", &["__rt_decref_any"]),
    ("__rt_filter_preg_match", &[]),
];

/// Builds one export fixture with the given C name, parameter types and return type.
fn export(name: &str, params: &[PhpType], return_type: PhpType) -> ExportedFunction {
    let count = params.len();
    let source_sig = FunctionSig {
        params: params
            .iter()
            .enumerate()
            .map(|(index, ty)| (format!("p{index}"), ty.clone()))
            .collect(),
        param_type_exprs: vec![None; count],
        param_attributes: vec![Vec::new(); count],
        defaults: vec![None; count],
        return_type: return_type.clone(),
        declared_return: true,
        by_ref_return: false,
        ref_params: vec![false; count],
        declared_params: vec![true; count],
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    ExportedFunction {
        name: name.to_string(),
        c_name: name.to_string(),
        php_void_return: return_type == PhpType::Void,
        source_sig: source_sig.clone(),
        internal_sig: source_sig,
        span: Span::dummy(),
    }
}

/// Adds the generated surplus-argument collector some programs give an export's body.
fn with_hidden_collector(mut export: ExportedFunction) -> ExportedFunction {
    export.internal_sig.params.push((
        crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
        PhpType::Array(Box::new(PhpType::Mixed)),
    ));
    export.internal_sig.param_type_exprs.push(None);
    export.internal_sig.param_attributes.push(Vec::new());
    export.internal_sig.defaults.push(None);
    export.internal_sig.ref_params.push(false);
    export.internal_sig.declared_params.push(false);
    export.internal_sig.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());
    export
}

/// Seven ints, one string and nine floats: more of each class than its argument registers.
fn mixed_stack_params() -> Vec<PhpType> {
    let mut params = vec![PhpType::Int; 7];
    params.push(PhpType::Str);
    params.extend(vec![PhpType::Float; 9]);
    params
}

/// Every return kind and stack-argument shape a library export can have, with the number of
/// 8-byte words its C caller passes on the stack under SysV x86_64.
pub(crate) fn fixture_exports() -> Vec<(ExportedFunction, usize)> {
    let ints = |count: usize| vec![PhpType::Int; count];
    vec![
        (export("ret_int", &[PhpType::Int], PhpType::Int), 0),
        (export("ret_float", &[PhpType::Float, PhpType::Float], PhpType::Float), 0),
        (export("ret_bool", &[PhpType::Bool], PhpType::Bool), 0),
        (export("ret_void", &[], PhpType::Void), 0),
        (export("ret_from_string", &[PhpType::Str], PhpType::Int), 0),
        (export("ret_owned_string", &[PhpType::Str], PhpType::Str), 0),
        (export("ret_owned_string_wide", &ints(6), PhpType::Str), 2),
        (export("ret_int_odd_stack", &ints(9), PhpType::Int), 3),
        (export("ret_int_even_stack", &ints(8), PhpType::Int), 2),
        (with_hidden_collector(export("ret_collector", &[PhpType::Int], PhpType::Int)), 0),
        // 7 ints, a string (two more integer words) and 9 floats: three integer words and one
        // float word reach the stack, interleaved in parameter order.
        (export("ret_mixed_stack", &mixed_stack_params(), PhpType::Float), 4),
        // An export may take the shim body's would-be name; the body label is assembler-local.
        (export("foo", &[PhpType::Int], PhpType::Int), 0),
        (export("foo_sysv_body", &[PhpType::Int], PhpType::Int), 0),
    ]
}

/// Emits the fixture library (exports plus lifecycle) for one target and emitter flavour.
pub(crate) fn fixture_library_asm(mut emitter: Emitter, apm: Option<LibraryApm>) -> String {
    let target = emitter.target;
    let mut data = DataSection::new();
    let fixtures = fixture_exports();
    let exports = fixtures.iter().map(|(export, _)| export).collect::<Vec<_>>();
    emit_cdylib_exports(&mut emitter, &mut data, target, &exports, false, Some("__rt_startup"), apm);
    emitter.output()
}

/// Returns the instruction and label lines that follow `label:` up to the next section start.
fn lines_after<'a>(asm: &'a str, label: &str) -> Vec<&'a str> {
    let header = format!("{label}:");
    let start = asm
        .lines()
        .position(|line| line.trim() == header)
        .unwrap_or_else(|| panic!("{label} is not emitted:\n{asm}"));
    asm.lines()
        .skip(start + 1)
        .map(str::trim)
        .take_while(|line| !line.starts_with(".section") && !line.starts_with(".globl"))
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with('#'))
        .collect()
}

/// Asserts that `entry` is the callee-saved shim around its body and that the body returns
/// only into the shim, so every exit restores the host's rbx and r12-r15.
fn assert_preserving_entry(asm: &str, entry: &str, stack_words: usize) {
    assert_preserving_entry_with_tails(asm, entry, stack_words, &["__rt_heap_free_safe"]);
}

/// [`assert_preserving_entry`] for a body that may also tail-jump into one of `tails`, whose
/// own `ret` then returns into the shim.
fn assert_preserving_entry_with_tails(asm: &str, entry: &str, stack_words: usize, tails: &[&str]) {
    let body = body_label(entry);
    let shim = lines_after(asm, entry);
    let mut expected = SAVED.iter().map(|reg| format!("push {reg}")).collect::<Vec<_>>();
    let padding = if stack_words % 2 == 1 { 8 } else { 0 };
    if padding != 0 {
        expected.push("sub rsp, 8".to_string());
    }
    let source = 48 + padding + 8 * stack_words.saturating_sub(1);
    expected.extend((0..stack_words).map(|_| format!("push QWORD PTR [rsp + {source}]")));
    expected.push(format!("call {body}"));
    if stack_words * 8 + padding != 0 {
        expected.push(format!("add rsp, {}", stack_words * 8 + padding));
    }
    expected.extend(SAVED.iter().rev().map(|reg| format!("pop {reg}")));
    expected.push("ret".to_string());
    expected.push(format!("{body}:"));
    assert!(
        shim.len() > expected.len(),
        "{entry}: the shim must be followed by its body:\n{}",
        shim.join("\n")
    );
    assert_eq!(
        shim[..expected.len()].to_vec(),
        expected,
        "{entry} must save rbx/r12-r15 before any wrapper code (and so before _setjmp) and \
         restore them before its only ret"
    );

    // The body is reached only by the shim's call and every exit is a `ret` back into it.
    let body_lines = &shim[expected.len()..];
    let local_labels = body_lines
        .iter()
        .filter_map(|line| line.strip_suffix(':'))
        .collect::<Vec<_>>();
    let rets = body_lines.iter().filter(|line| **line == "ret").count();
    let tail_call = body_lines
        .iter()
        .any(|line| tails.iter().any(|tail| *line == format!("jmp {tail}")));
    assert!(rets > 0 || tail_call, "{entry}: the body must return into the shim");
    for line in body_lines {
        let Some((mnemonic, target)) = line.split_once(' ') else { continue };
        if !mnemonic.starts_with('j') {
            continue;
        }
        // GAS numeric local labels (`961:`) are referenced as `961f` / `961b`.
        let numeric = target
            .strip_suffix(['f', 'b'])
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        let local = numeric.map_or(local_labels.contains(&target), |digits| {
            local_labels.contains(&digits)
        });
        assert!(
            local || tails.contains(&target),
            "{entry}: `{line}` leaves the body without returning through the shim"
        );
        assert_ne!(target, entry, "{entry}: the body must never re-enter the shim");
    }
    for reg in SAVED {
        assert!(
            !body_lines.iter().any(|line| *line == format!("pop {reg}")),
            "{entry}: the body must not pop {reg}; the shim owns the host's copy"
        );
    }
}

/// The assembler-local label of the body behind `entry`'s shim on linux-x86_64.
fn body_label(entry: &str) -> String {
    format!(".L{entry}_sysv_body")
}

/// Asserts that no label is defined twice, which `as` rejects ("already defined").
fn assert_labels_unique(asm: &str) {
    let mut seen = std::collections::HashSet::new();
    for line in asm.lines() {
        // GAS numeric labels (`961:`) may legitimately repeat.
        let Some(label) = line.strip_suffix(':').filter(|label| {
            !label.contains(char::is_whitespace) && !label.bytes().all(|byte| byte.is_ascii_digit())
        }) else {
            continue;
        };
        assert!(seen.insert(label), "label {label} is defined twice");
    }
}

/// Counts the `ret` paths of an export body so the test proves it inspected every exit.
fn body_rets(asm: &str, entry: &str) -> usize {
    lines_after(asm, &body_label(entry))
        .iter()
        .filter(|line| **line == "ret")
        .count()
}

/// The x86_64 cdylib and staticlib entries a C host calls save rbx and r12-r15 before the
/// wrapper's `_setjmp` and restore them on every return path: success, PHP exception,
/// allocation failure, runtime failure and invalid arguments. Fails with the shim removed.
#[test]
fn x86_64_library_entries_preserve_sysv_callee_saved_registers() {
    // macos-x86_64 is outside the supported matrix (its C calls are not implemented).
    let target = Target::new(Platform::Linux, Arch::X86_64);
    for (flavour, emitter) in [
        ("cdylib", Emitter::new_cdylib(target)),
        ("staticlib", Emitter::new_staticlib(target)),
    ] {
        let asm = fixture_library_asm(emitter, None);
        assert_labels_unique(&asm);
        for (export, stack_words) in fixture_exports() {
            let entry = target.extern_symbol(&export.c_name);
            assert_preserving_entry(&asm, &entry, stack_words);
            assert_eq!(
                c_stack_words_of(&export),
                stack_words,
                "{flavour} {entry}: the fixture's stack-word count"
            );
            // Success, exception, allocation, runtime and invalid-argument exits.
            let rets = body_rets(&asm, &entry);
            assert!(rets >= 5, "{flavour} {entry}: only {rets} return paths");
            let setjmp = lines_after(&asm, &body_label(&entry))
                .iter()
                .any(|line| line.starts_with("call") && line.contains("_setjmp"));
            assert!(setjmp, "{flavour} {entry}: the boundary runs _setjmp");
        }
        for lifecycle in LIFECYCLE_ENTRIES {
            assert_preserving_entry(&asm, &target.extern_symbol(lifecycle), 0);
        }
    }
}

/// The stack-word count the wrappers compute for one export on linux-x86_64.
fn c_stack_words_of(export: &ExportedFunction) -> usize {
    let emitter = Emitter::new_cdylib(Target::new(Platform::Linux, Arch::X86_64));
    boundary::c_stack_words(&emitter, export)
}

/// The phpext object-retain entry reaches `__rt_incref`, so it carries the shim too; the
/// lifecycle entries phpext shares with cdylib keep theirs.
#[test]
fn x86_64_phpext_runtime_entries_preserve_sysv_callee_saved_registers() {
    let target = Target::new(Platform::Linux, Arch::X86_64);
    let mut emitter = Emitter::new_cdylib(target);
    let mut data = DataSection::new();
    emit_phpext_exports(&mut emitter, &mut data, target, &[], false, None);
    let asm = emitter.output();
    assert_labels_unique(&asm);
    assert_preserving_entry(&asm, "elephc_php_native_object_retain", 0);
    for lifecycle in LIFECYCLE_ENTRIES {
        assert_preserving_entry(&asm, lifecycle, 0);
    }
}

/// A name `label_global` already shims for the eval bridge gets exactly one shim: a second
/// one would define its body label twice and the file would not assemble.
#[test]
fn x86_64_eval_bridge_names_are_not_shimmed_twice() {
    let mut emitter = Emitter::new_cdylib(Target::new(Platform::Linux, Arch::X86_64));
    emitter.label_global_c_entry("__elephc_eval_x", 0);
    emitter.instruction("ret");                                                 // end the body so the fixture is a whole entry
    let asm = emitter.output();
    assert_labels_unique(&asm);
    assert_eq!(asm.matches("push rbx").count(), 1, "{asm}");
}

/// The `__elephc_eval_*` family belongs to `label_global`: the callable invokers save what they
/// use and stay unshimmed through this path too, as they do through `label_global`.
#[test]
fn x86_64_eval_callable_invokers_keep_their_own_convention() {
    let mut emitter = Emitter::new_cdylib(Target::new(Platform::Linux, Arch::X86_64));
    emitter.label_global_c_entry("__elephc_eval_callable_invoker_3", 0);
    let asm = emitter.output();
    assert!(!asm.contains("push rbx") && !asm.contains("_sysv_body"), "{asm}");
}

/// Rust bridges call these runtime entries, which reach helpers that use r12-r15 as
/// scratch, so on SysV x86_64 each one carries the shim (eval bridge, mbstring, filter).
#[test]
fn x86_64_rust_called_runtime_entries_preserve_sysv_callee_saved_registers() {
    let target = Target::new(Platform::Linux, Arch::X86_64);
    let asm = crate::codegen::generate_runtime_with_features(
        8_388_608,
        target,
        crate::codegen_support::RuntimeFeatures {
            mbstring: true,
            filter: true,
            regex: true,
            ..crate::codegen_support::RuntimeFeatures::none()
        },
    );
    for (entry, tails) in RUST_CALLED_RUNTIME_ENTRIES {
        assert_preserving_entry_with_tails(&asm, entry, 0, tails);
    }
}

/// Under `--with-apm` the public symbol is a trampoline that only calls the Rust probes and
/// the renamed wrapper; the wrapper keeps the shim, so the host's registers still survive.
#[test]
fn x86_64_apm_trampolines_reach_a_preserving_wrapper() {
    let target = Target::new(Platform::Linux, Arch::X86_64);
    let apm = LibraryApm { collector: false, rules: false };
    let asm = fixture_library_asm(Emitter::new_cdylib(target), Some(apm));
    assert_labels_unique(&asm);
    for (export, stack_words) in fixture_exports() {
        let inner = target.extern_symbol(&format!("{}{}", apm::INNER_PREFIX, export.c_name));
        assert_preserving_entry(&asm, &inner, stack_words);
        let trampoline = lines_after(&asm, &target.extern_symbol(&export.c_name));
        for reg in SAVED {
            assert!(
                !trampoline.iter().any(|line| line.contains(reg)),
                "{}: the trampoline must leave {reg} to the wrapper's shim",
                export.c_name
            );
        }
    }
}

/// AArch64 library entries are unchanged: no x86 shim, and the wrapper itself never touches
/// x19-x28 or d8-d15, leaving them to the frames below it (which save what they use) and to
/// `_setjmp`/`_longjmp` on the escape paths.
#[test]
fn aarch64_library_entries_leave_callee_saved_registers_alone() {
    let callee_saved = (19..=28)
        .flat_map(|index| [format!("x{index}"), format!("w{index}")])
        .chain((8..=15).flat_map(|index| [format!("d{index}"), format!("s{index}"), format!("v{index}")]))
        .collect::<Vec<_>>();
    for target in [
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::MacOS, Arch::AArch64),
    ] {
        let asm = fixture_library_asm(Emitter::new_cdylib(target), None);
        let mut entries = fixture_exports()
            .into_iter()
            .map(|(export, _)| export.c_name)
            .collect::<Vec<_>>();
        entries.extend(LIFECYCLE_ENTRIES.map(str::to_string));
        let symbols = entries.iter().map(|entry| target.extern_symbol(entry)).collect::<Vec<_>>();
        // No shim: the only `_sysv_body` labels are the fixture's own export symbols.
        for line in asm.lines().map(str::trim) {
            let Some(label) = line.strip_suffix(':') else { continue };
            assert!(
                !label.ends_with("_sysv_body") || symbols.iter().any(|symbol| symbol == label),
                "{target:?}: shim body label `{label}`:\n{asm}"
            );
        }
        for symbol in &symbols {
            for line in lines_after(&asm, symbol) {
                assert!(
                    line != "push rbx" && !line.starts_with("call "),
                    "{target:?} {symbol}: x86 shim line `{line}`"
                );
            }
        }
        for entry in entries {
            let symbol = target.extern_symbol(&entry);
            for line in lines_after(&asm, &symbol) {
                let operands = line.split_once(' ').map_or("", |(_, rest)| rest);
                for reg in operands.split(|c: char| !c.is_ascii_alphanumeric()) {
                    assert!(
                        !callee_saved.iter().any(|saved| saved == reg),
                        "{target:?} {symbol}: `{line}` touches the host's {reg}"
                    );
                }
            }
        }
    }
}
