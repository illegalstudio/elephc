//! Purpose:
//! Emits C-ABI wrappers used by the optional `elephc-magician` bridge crate.
//! Adapts Rust staticlib calls to elephc's internal runtime value helper ABI.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` when `RuntimeFeatures.eval` is enabled.
//!
//! Key details:
//! - Exported wrapper labels use platform C-symbol mangling because they are
//!   referenced from Rust object files, while internal `__rt_*` calls keep the
//!   existing assembly ABI.
//! - Native eval fragments share value wrappers but never emit Rust scope adapters.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime_features::RuntimeFeatures;
use crate::codegen_support::runtime::UNCAUGHT_EXIT_STATUS;
use crate::codegen_support::sentinels::emit_branch_if_null_container;

const EVAL_RUNTIME_TAG_MIXED: elephc_memoir::ValueTag = elephc_memoir::ValueTag::MIXED;
const INVOKER_ARG_REF_CELL_TAG: elephc_memoir::ValueTag =
    elephc_memoir::ValueTag::REFERENCE_CELL;

/// Emits every eval value wrapper required by `libelephc-magician`.
pub(crate) fn emit_eval_bridge_runtime(emitter: &mut Emitter, features: RuntimeFeatures) {
    emit_eval_value_runtime(emitter, features);
    emit_object_clone_shallow_eval_export(emitter);
    emit_magic_set_guard_eval_exports(emitter);
    scope_release::emit(emitter);
    owner_frames::emit(emitter);
    callable_projection::emit(emitter);
    elephc_memoir::eval_registration_rows::emit(emitter);
}

/// Emits self-contained value wrappers shared by native eval fragments and Magician.
pub(crate) fn emit_eval_value_runtime(emitter: &mut Emitter, features: RuntimeFeatures) {
    emitter.blank();
    emitter.comment("--- runtime: eval bridge value wrappers ---");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_wrappers(emitter, features),
        Arch::X86_64 => emit_x86_64_wrappers(emitter, features),
    }
    emit_gc_lifecycle_wrappers(emitter);
    release_boundary::emit(emitter);
    bit_not::emit(emitter);
    array_reference_query::emit_array_entry_reference_query(emitter);
    resources::emit_resource_inventory_wrapper(emitter);
    backtrace::emit_backtrace_entry_wrapper(emitter);
    lifecycle::emit(emitter);
    output::emit(emitter);
    debug::emit(emitter);
    array_next_index::emit(emitter);
    native_reference_cells::emit(emitter);
    callable_adapter::emit(emitter);
    spl_storage_write::emit(emitter);
    if features.mbstring || features.eval_bridge { string_literal::emit(emitter); }
}

/// Emits the boxed shallow-clone adapter shared by Magician and PHP 8.5 `clone()`.
pub(crate) fn emit_object_clone_shallow_runtime(emitter: &mut Emitter, native_validation: bool) {
    emitter.blank();
    emitter.comment("--- runtime: boxed object shallow clone ---");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_object_clone_shallow_wrapper(emitter, native_validation),
        Arch::X86_64 => emit_x86_64_object_clone_shallow_wrapper(emitter, native_validation),
    }
}

/// Exposes the native clone adapter through the C ABI expected by Magician.
fn emit_object_clone_shallow_eval_export(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_object_clone_shallow");
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("b __rt_object_clone_shallow_boxed"), // tail-call the native clone adapter through the eval C export
        Arch::X86_64 => emitter.instruction("jmp __rt_object_clone_shallow_boxed"), // tail-call the native clone adapter through the eval C export
    }
}

/// Exposes the shared native `__set` recursion guard through Magician's C ABI.
fn emit_magic_set_guard_eval_exports(emitter: &mut Emitter) {
    let branch = match emitter.target.arch {
        Arch::AArch64 => "b",
        Arch::X86_64 => "jmp",
    };
    for (wrapper, target) in [
        ("__elephc_eval_magic_set_guard_push", "__rt_magic_set_guard_push"),
        ("__elephc_eval_magic_set_guard_pop", "__rt_magic_set_guard_pop"),
    ] {
        label_c_global(emitter, wrapper);
        emitter.instruction(&format!("{branch} {target}"));                     // tail-call the internal guard without changing its assembly ABI
    }
}


mod aarch64_values_classes;
mod aarch64_arrays;
#[cfg(test)]
mod key_normalization_tests;
mod array_iter_value;
pub(crate) mod array_next_index;
mod reference_values;
mod native_reference_cells;
mod callable_adapter;
mod callable_projection;
#[cfg(test)]
mod register_rows;
mod spl_storage_write;
mod lifecycle;
mod output;
mod debug;
mod mbstring;
pub(crate) mod string_literal;
mod aarch64_casts;
mod aarch64_numeric;
mod aarch64_compare;
mod aarch64_output;
mod x86_64_values_classes;
mod x86_64_arrays;
mod x86_64_casts;
mod x86_64_numeric;
mod x86_64_compare;
mod x86_64_output;
mod raw_object_helpers;
mod array_reference_query;
mod aarch64_reflection_names;
mod aarch64_reflection_members;
mod x86_64_reflection_names;
mod x86_64_reflection_members;
mod reflection_name_tables;
mod reflection_class_flags;
mod aarch64_clone;
mod x86_64_clone;
mod clone_rejections;
mod runtime_builtin_dispatch;
mod serialization;
mod memory;
mod resources;
mod backtrace;
mod gc_boundary;
mod release_boundary;
mod bit_not;
mod scope_release;
mod owner_frames;

#[allow(unused_imports)]
use aarch64_values_classes::*;
#[allow(unused_imports)]
use aarch64_arrays::*;
#[allow(unused_imports)]
use aarch64_casts::*;
#[allow(unused_imports)]
use aarch64_numeric::*;
#[allow(unused_imports)]
use aarch64_compare::*;
#[allow(unused_imports)]
use aarch64_output::*;
#[allow(unused_imports)]
use x86_64_values_classes::*;
#[allow(unused_imports)]
use x86_64_arrays::*;
#[allow(unused_imports)]
use x86_64_casts::*;
#[allow(unused_imports)]
use x86_64_numeric::*;
#[allow(unused_imports)]
use x86_64_compare::*;
#[allow(unused_imports)]
use x86_64_output::*;
#[allow(unused_imports)]
use raw_object_helpers::*;
#[allow(unused_imports)]
use aarch64_reflection_names::*;
#[allow(unused_imports)]
use aarch64_reflection_members::*;
#[allow(unused_imports)]
use x86_64_reflection_names::*;
#[allow(unused_imports)]
use x86_64_reflection_members::*;
#[allow(unused_imports)]
use reflection_name_tables::*;
#[allow(unused_imports)]
use reflection_class_flags::*;
#[allow(unused_imports)]
use aarch64_clone::*;
#[allow(unused_imports)]
use x86_64_clone::*;
#[allow(unused_imports)]
use clone_rejections::*;
#[allow(unused_imports)]
use runtime_builtin_dispatch::*;

/// Emits ARM64 C-ABI wrappers around the internal mixed value helpers.
fn emit_aarch64_wrappers(emitter: &mut Emitter, features: RuntimeFeatures) {
    emit_aarch64_values_classes(emitter);
    emit_aarch64_arrays(emitter);
    array_iter_value::emit(emitter);
    reference_values::emit(emitter);
    emit_aarch64_casts(emitter);
    emit_aarch64_numeric(emitter);
    emit_aarch64_compare(emitter);
    emit_aarch64_output(emitter);
    emit_aarch64_runtime_builtin_dispatch(emitter, features);
    memory::emit_boundaries(emitter);
    serialization::emit_boundaries(emitter);
}

/// Emits Linux x86_64 C-ABI wrappers around the internal mixed value helpers.
fn emit_x86_64_wrappers(emitter: &mut Emitter, features: RuntimeFeatures) {
    emit_x86_64_values_classes(emitter);
    emit_x86_64_arrays(emitter);
    array_iter_value::emit(emitter);
    reference_values::emit(emitter);
    emit_x86_64_casts(emitter);
    emit_x86_64_numeric(emitter);
    emit_x86_64_compare(emitter);
    emit_x86_64_output(emitter);
    emit_x86_64_runtime_builtin_dispatch(emitter, features);
    memory::emit_boundaries(emitter);
    serialization::emit_boundaries(emitter);
}

/// Emits a global label with platform C-symbol mangling.
fn label_c_global(emitter: &mut Emitter, name: &str) {
    let symbol = emitter.target.extern_symbol(name);
    emitter.label_global(&symbol);
}

/// Exposes GC controls, bounding collection exceptions before returning to Rust.
fn emit_gc_lifecycle_wrappers(emitter: &mut Emitter) {
    gc_boundary::emit_gc_collection_boundary(emitter);
    let branch = match emitter.target.arch {
        Arch::AArch64 => "b",
        Arch::X86_64 => "jmp",
    };
    for (wrapper, target) in [
        ("__elephc_eval_gc_disable", "__rt_gc_disable"),
        ("__elephc_eval_gc_enable", "__rt_gc_enable"),
        ("__elephc_eval_gc_enabled", "__rt_gc_enabled"),
        ("__elephc_eval_gc_mem_caches", "__rt_gc_mem_caches"),
        ("__elephc_eval_gc_status_metric", "__rt_gc_status_metric"),
    ] {
        label_c_global(emitter, wrapper);
        emitter.instruction(&format!("{branch} {target}"));                     // non-collecting controls return through their internal runtime helper
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Emits the whole eval bridge for one target and returns the assembly text.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        emit_eval_bridge_runtime(&mut emitter, RuntimeFeatures::all());
        emitter.output()
    }

    /// Unmatched metadata rows keep their cursor live; comparisons restore it before branching.
    #[test]
    fn reflection_method_scan_keeps_cursor_across_comparisons_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for pic in [false, true] {
                let mut emitter = Emitter::new(target);
                emitter.pic_data_refs = pic;
                let arm = target.arch == Arch::AArch64;
                if arm { emit_aarch64_eval_reflection_method_flags(&mut emitter); }
                else { emit_x86_64_eval_reflection_method_flags(&mut emitter); }
                let asm = emitter.output();
                let suffix = if arm { "" } else { "_x86" };
                let prefix = "__elephc_eval_reflection_method_flags";
                let skip = asm.split_once(&format!("{prefix}_skip{suffix}:\n")).unwrap().1
                    .split_once(&format!("{prefix}_miss{suffix}:\n")).unwrap().0;
                assert!(!skip.contains("[sp") && !skip.contains("[rbp"),
                    "{name}, pic={pic}: a row mismatch needs no spill traffic");
                let call = if arm { "bl __rt_strcasecmp" } else { "call __rt_strcasecmp" };
                let restore = if arm { "ldr x10, [sp, #40]" }
                    else { "mov r10, QWORD PTR [rbp - 48]" };
                let branch = format!("{} {prefix}_skip{suffix}", if arm { "b.ne" } else { "jne" });
                let comparisons = asm.split(call).skip(1).collect::<Vec<_>>();
                assert_eq!(comparisons.len(), 2, "{name}, pic={pic}");
                let before_compare = asm.split_once(call).unwrap().0;
                assert!(before_compare.contains(if arm { "ldr x2, [sp, #24]" }
                    else { "cmp rcx, QWORD PTR [rbp - 32]" }),
                    "{name}, pic={pic}: reject both unequal lengths before comparing class bytes");
                assert!(asm.contains("_eval_reflection_method_index"), "{name}, pic={pic}");
                let restore_candidates = if arm { "ldr x8, [sp, #56]" }
                    else { "mov r8, QWORD PTR [rbp - 64]" };
                for comparison in comparisons {
                    assert!(comparison.find(restore_candidates).unwrap() < comparison.find(&branch).unwrap(),
                        "{name}, pic={pic}: a failed comparison resumes the candidate pointer list");
                    assert!(comparison.find(restore).unwrap() < comparison.find(&branch).unwrap(),
                        "{name}, pic={pic}: both mismatch paths retain the original table cursor");
                }
                if !arm {
                    let scan = asm.split_once(&format!("{prefix}_loop_x86:\n")).unwrap().1
                        .split_once("call __rt_strcasecmp").unwrap().0;
                    assert!(scan.contains("cmp r11, r9") && !scan.contains("cmp r11, r10"),
                        "{name}: the row-count reload must not overwrite the cursor");
                }
            }
        }
    }

    /// Candidate indexes and both native lookup implementations assemble on every supported target.
    #[test]
    #[ignore = "requires clang with ELF and Apple AArch64 assembler support"]
    fn reflection_method_index_assembles_on_all_supported_targets() {
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            /// Removes this test's assembly and object files on success or failure.
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let scratch = Scratch(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("memoir-member-index-{}-{nonce}", std::process::id())));
        std::fs::create_dir(&scratch.0).unwrap();
        for (name, triple) in [
            ("linux-x86_64", "x86_64-unknown-linux-gnu"),
            ("linux-aarch64", "aarch64-unknown-linux-gnu"),
            ("macos-aarch64", "arm64-apple-macos11"),
            ("ios-arm64", "arm64-apple-ios14"),
            ("ios-sim-arm64", "arm64-apple-ios14-simulator"),
        ] {
            for pic in [false, true] {
                let target = Target::parse(name).unwrap();
                let mut emitter = Emitter::new(target);
                emitter.pic_data_refs = pic;
                if target.arch == Arch::AArch64 { emit_aarch64_eval_reflection_method_flags(&mut emitter); }
                else { emit_x86_64_eval_reflection_method_flags(&mut emitter); }
                let syntax = if target.arch == Arch::X86_64 { ".intel_syntax noprefix\n" } else { "" };
                let mut asm = format!("{syntax}.text\n{}\n.data\n.p2align 3\n_eval_reflection_methods:\n.zero 168\n", emitter.output());
                elephc_memoir::values::reflection_metadata::append_member_index(
                    &mut asm, "_eval_reflection_method_index", "_eval_reflection_methods", &[0, 64, 7],
                );
                let source = scratch.0.join(format!("{name}-{pic}.s"));
                std::fs::write(&source, asm).unwrap();
                let result = std::process::Command::new("clang").args(["-target", triple, "-c"])
                    .arg(&source).arg("-o").arg(source.with_extension("o")).output().unwrap();
                assert!(result.status.success(), "{name}, pic={pic}: {}", String::from_utf8_lossy(&result.stderr));
            }
        }
    }

    /// The native clone body is emitted exactly once when native clone or the eval bridge can
    /// reach it, while the C ABI export remains exclusive to the full eval bridge.
    ///
    /// It used to live inside the eval-only class wrappers, so an ordinary `clone()` program
    /// had no adapter to call while an eval-enabled one would now define it twice. Counting the
    /// label definition is what keeps both halves of that move honest.
    #[test]
    fn the_boxed_shallow_clone_adapter_is_defined_once_per_program() {
        use crate::codegen_support::runtime::emit_runtime;
        use crate::codegen_support::runtime_features::RuntimeFeatures;

        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            for (features, expected_native, expected_eval_export) in [
                (RuntimeFeatures::none(), 0, 0),
                (
                    RuntimeFeatures {
                        object_clone: true,
                        ..RuntimeFeatures::none()
                    },
                    1,
                    0,
                ),
                (
                    RuntimeFeatures {
                        eval_bridge: true,
                        ..RuntimeFeatures::none()
                    },
                    1,
                    1,
                ),
            ] {
                let mut emitter = Emitter::new(target);
                emit_runtime(&mut emitter, features);
                let asm = emitter.output();
                assert_eq!(
                    asm.matches("__rt_object_clone_shallow_boxed:\n").count(),
                    expected_native,
                    "{target:?}: wrong native clone adapter definition count"
                );
                let eval_export = format!(
                    "{}:\n",
                    target.extern_symbol("__elephc_eval_value_object_clone_shallow")
                );
                assert_eq!(
                    asm.matches(&eval_export).count(),
                    expected_eval_export,
                    "{target:?}: wrong eval clone export definition count"
                );
            }
        }
    }

    /// Magician reaches the native magic-property recursion guard through target-mangled C
    /// exports, while generated assembly continues to call the internal runtime labels.
    #[test]
    fn magic_set_guard_exports_follow_the_c_abi_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            for (wrapper, internal) in [
                ("__elephc_eval_magic_set_guard_push", "__rt_magic_set_guard_push"),
                ("__elephc_eval_magic_set_guard_pop", "__rt_magic_set_guard_pop"),
            ] {
                let export = format!("{}:\n", target.extern_symbol(wrapper));
                assert_eq!(asm.matches(&export).count(), 1, "{target:?}: missing {wrapper}");
                let tail_call = match target.arch {
                    Arch::AArch64 => format!("b {internal}"),
                    Arch::X86_64 => format!("jmp {internal}"),
                };
                assert!(asm.contains(&tail_call), "{target:?}: {wrapper} must tail-call {internal}");
            }
        }
    }

    /// Byte views bypass allocating string casts on both architectures and all Apple variants.
    #[test]
    fn string_byte_views_borrow_existing_payloads_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            let start = format!("{}:\n", target.extern_symbol("__elephc_eval_value_string_bytes"));
            let end = format!("{}:\n", target.extern_symbol("__elephc_eval_value_truthy"));
            let wrapper = asm.split_once(&start).unwrap().1.split_once(&end).unwrap().0;
            let unbox = wrapper.find("__rt_mixed_unbox").unwrap();
            let cast = wrapper.find("__rt_mixed_cast_string").unwrap();
            let store = wrapper.find("__elephc_eval_value_string_bytes_store:").unwrap();
            assert!(unbox < cast && cast < store, "{target:?}: inspect before fallback cast");
            match target.arch {
                Arch::AArch64 => assert!(wrapper.contains("b.eq __elephc_eval_value_string_bytes_store")),
                Arch::X86_64 => {
                    assert!(wrapper.contains("jmp __elephc_eval_value_string_bytes_store"));
                    assert!(wrapper.contains("sub rsp, 32") && wrapper.contains("add rsp, 32"));
                    let borrowed = wrapper.split_once("call __rt_mixed_unbox").unwrap().1
                        .split_once("jmp __elephc_eval_value_string_bytes_store").unwrap().0;
                    assert!(borrowed.contains("mov rax, rdi"), "borrow the unboxed pointer");
                    assert!(!borrowed.contains("mov rdx,"), "preserve the unboxed length in rdx");
                }
            }
        }
    }

    /// String reversal borrows existing bytes and boxes only its result on every supported target.
    #[test]
    fn strrev_borrows_string_inputs_before_scalar_cast_fallback_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let asm = emit_for(target);
            let start = format!("{}:\n", target.extern_symbol("__elephc_eval_value_strrev"));
            let end = format!("{}:\n", target.extern_symbol("__elephc_eval_value_fdiv"));
            let wrapper = asm.split_once(&start).unwrap().1.split_once(&end).unwrap().0;
            let unbox = wrapper.find("__rt_mixed_unbox").unwrap();
            let cast = wrapper.find("__rt_mixed_cast_string").unwrap();
            let reverse = wrapper.find("__elephc_eval_value_strrev_reverse:").unwrap();
            assert!(unbox < cast && cast < reverse, "{name}: inspect before scalar fallback");
            assert_eq!(wrapper.matches("__rt_mixed_from_value").count(), 1, "{name}");
            assert!(!wrapper.contains("__rt_str_persist"), "{name}");
            match target.arch {
                Arch::AArch64 => {
                    assert!(wrapper.contains("b.eq __elephc_eval_value_strrev_reverse"), "{name}");
                    assert!(wrapper.contains("sub sp, sp, #32") && wrapper.contains("add sp, sp, #32"));
                }
                Arch::X86_64 => {
                    assert!(wrapper.contains("mov rax, rdi\n    jmp __elephc_eval_value_strrev_reverse"));
                    assert!(wrapper.contains("sub rsp, 16") && wrapper.contains("add rsp, 16"));
                }
            }
        }
    }

    /// Resource and backtrace inventory adapters export their C ABI on every supported target.
    #[test]
    fn core_inventory_wrappers_apply_platform_c_symbol_mangling() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            for wrapper in [
                "__elephc_eval_resource_inventory",
                "__elephc_eval_resource_state",
                "__elephc_eval_backtrace_entry",
            ] {
                let symbol = target.extern_symbol(wrapper);
                assert!(asm.contains(&format!(".globl {symbol}\n")), "{target:?}: missing export {symbol}");
                assert!(asm.contains(&format!("{symbol}:\n")), "{target:?}: missing label {symbol}");
            }
            assert!(asm.contains("__elephc_eval_resource_state_closed:"), "{target:?}");
        }
    }

    /// Verifies GC bridge exports use the platform C symbol while targeting internal helpers.
    #[test]
    fn gc_lifecycle_wrappers_apply_platform_c_symbol_mangling() {
        for (target, c_prefix, branch) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "_",
                "b",
            ),
            (
                Target::new_apple(Arch::AArch64, AppleVariant::IOS),
                "_",
                "b",
            ),
            (
                Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
                "_",
                "b",
            ),
            (
                Target::new(Platform::Linux, Arch::AArch64),
                "",
                "b",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "",
                "jmp",
            ),
        ] {
            let asm = emit_for(target);
            for (wrapper, internal) in [
                ("__elephc_eval_gc_disable", "__rt_gc_disable"),
                ("__elephc_eval_gc_enable", "__rt_gc_enable"),
                ("__elephc_eval_gc_enabled", "__rt_gc_enabled"),
                ("__elephc_eval_gc_mem_caches", "__rt_gc_mem_caches"),
                ("__elephc_eval_gc_status_metric", "__rt_gc_status_metric"),
            ] {
                let export = format!("{c_prefix}{wrapper}:");
                let tail = format!("{branch} {internal}");
                assert!(asm.contains(&export), "missing {export} on {target:?}:\n{asm}");
                assert!(asm.contains(&tail), "missing {tail} on {target:?}:\n{asm}");
            }
        }
    }

    /// Pins the AArch64 tag-9 arm of `__elephc_eval_value_cast_string`.
    ///
    /// The eval bridge re-implements its own tag dispatch rather than calling
    /// `__rt_mixed_cast_string`, so fixing the boxed-Mixed cast alone left
    /// `strval($r)` inside a runtime-interpreted `eval()` returning the EMPTY string
    /// while PHP 8.5.6 returned `Resource id #5`. Both dispatches must carry the arm.
    #[test]
    fn aarch64_eval_string_cast_renders_resources() {
        let asm = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        assert!(
            asm.contains("    cmp x0, #9\n    b.eq __elephc_eval_value_cast_string_resource\n"),
            "{asm}"
        );
        assert!(asm.contains("__elephc_eval_value_cast_string_resource:\n"), "{asm}");
        assert!(asm.contains("bl __rt_resource_to_string"), "{asm}");
    }

    /// Pins the same arm on x86_64, so the eval bridge cannot render resources on one
    /// target and empty strings on the other.
    #[test]
    fn x86_64_eval_string_cast_renders_resources() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        assert!(
            asm.contains("    cmp rax, 9\n    je __elephc_eval_value_cast_string_resource_x86\n"),
            "{asm}"
        );
        assert!(asm.contains("__elephc_eval_value_cast_string_resource_x86:\n"), "{asm}");
        assert!(asm.contains("call __rt_resource_to_string"), "{asm}");
    }

    /// The eval arm hands the borrowed `_concat_buf` scratch straight to
    /// `__rt_mixed_from_value` with tag 1, which PERSISTS the bytes into a fresh boxed
    /// string. That copy is what makes returning scratch safe here: the Rust side owns a
    /// real boxed value and nothing ever frees the concat buffer.
    #[test]
    fn the_eval_resource_arm_boxes_a_persisted_string_on_both_targets() {
        for (target, label, next) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "__elephc_eval_value_cast_string_resource:\n",
                "__elephc_eval_value_cast_string_float:\n",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "__elephc_eval_value_cast_string_resource_x86:\n",
                "__elephc_eval_value_cast_string_float_x86:\n",
            ),
        ] {
            let asm = emit_for(target);
            let arm = asm
                .split(label)
                .nth(1)
                .unwrap_or_else(|| panic!("missing eval resource arm for {target:?}:\n{asm}"));
            let arm = arm.split(next).next().expect("resource arm precedes the float arm");
            assert!(
                arm.contains("__rt_mixed_from_value"),
                "the eval resource arm must box the formatted string ({target:?}):\n{arm}"
            );
            assert!(
                !arm.contains("__rt_heap_free"),
                "the eval resource arm must not free borrowed scratch ({target:?}):\n{arm}"
            );
        }
    }

    /// Pins the whole body of `__elephc_eval_value_hash_context` on AArch64.
    ///
    /// The symbol exists to stamp resource KIND 5 — eval-owned inert handle — into the
    /// high payload word, so `__rt_mixed_from_value` skips `__rt_resource_id_of` and
    /// `__rt_mixed_free_deep` runs no destructor. PHP 8's `hash_init()` returns a
    /// `HashContext` OBJECT and consumes nothing from the resource counter; routing eval's
    /// context through `__elephc_eval_value_resource` (which writes `xzr`, i.e. kind 0)
    /// burned an id and shifted every later `fopen()` in the request.
    ///
    /// The full four-line body is pinned rather than `contains("mov x2, #5")`, which
    /// `mov x2, #50` also satisfies. `mov x2, #5` next to a `b` (never a `bl`) is also the
    /// tail-branch shape this helper needs: it takes no frame and saves no link register.
    #[test]
    fn aarch64_boxes_eval_hash_contexts_as_inert_kind_five() {
        let asm = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        assert!(
            asm.contains(
                "__elephc_eval_value_hash_context:\n\
                 \x20   mov x1, x0\n\
                 \x20   mov x0, #9\n\
                 \x20   mov x2, #5\n\
                 \x20   b __rt_mixed_from_value\n"
            ),
            "{asm}"
        );
    }

    /// Pins the same body on x86_64, where the key already sits in `rdi` per the SysV ABI
    /// and the internal `__rt_mixed_from_value` contract is tag=rax, lo=rdi, hi=rsi.
    ///
    /// Without this the x86 half could be omitted or left writing `xor esi, esi` and every
    /// aarch64 pin above would still pass — the single-arch blind spot that has already
    /// let a runtime fix be deleted from one target in this tree.
    #[test]
    fn x86_64_boxes_eval_hash_contexts_as_inert_kind_five() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        assert!(
            asm.contains(
                ".L__elephc_eval_value_hash_context_sysv_body:\n\
                 \x20   mov eax, 9\n\
                 \x20   mov esi, 5\n\
                 \x20   jmp __rt_mixed_from_value\n"
            ),
            "{asm}"
        );
    }

    /// Pins that the hash-context wrapper is DISTINCT from the plain resource wrapper.
    ///
    /// The likeliest silent regression is someone "simplifying" the new symbol into an
    /// alias of `__elephc_eval_value_resource`: the magician side would still compile and
    /// link, every hash digest would still be correct, and the id leak would come back.
    /// The plain wrapper must keep zeroing the kind word (genuine eval resources — fopen,
    /// opendir, popen, sockets — MUST consume ids), and the hash wrapper must not.
    #[test]
    fn the_resource_and_hash_context_wrappers_stamp_different_kinds() {
        for (target, resource_zero, hash_kind) in [
            (Target::new(Platform::MacOS, Arch::AArch64), "mov x2, xzr", "mov x2, #5"),
            (Target::new(Platform::Linux, Arch::X86_64), "xor esi, esi", "mov esi, 5"),
        ] {
            let asm = emit_for(target);
            let resource_body = body_of(&asm, "__elephc_eval_value_resource");
            let hash_body = body_of(&asm, "__elephc_eval_value_hash_context");
            assert!(
                resource_body.contains(resource_zero),
                "genuine eval resources must stay kind 0 and keep consuming ids ({target:?}):\n{resource_body}"
            );
            assert!(
                hash_body.contains(hash_kind),
                "eval hash contexts must be stamped kind 5 ({target:?}):\n{hash_body}"
            );
            assert!(
                !hash_body.contains(resource_zero),
                "the hash-context wrapper must not zero the kind word ({target:?}):\n{hash_body}"
            );
        }
    }

    /// Pins the AArch64 eval key-sort bridge to the shared AOT regular comparator.
    #[test]
    fn aarch64_eval_key_sort_uses_native_regular_comparator() {
        let asm = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        let body = body_of(&asm, "__elephc_eval_value_regular_key_compare");
        assert!(body.contains("bl __rt_mixed_unbox"), "{body}");
        assert!(body.contains("bl __rt_key_compare_regular"), "{body}");
    }

    /// Pins the x86_64 eval key-sort bridge to the shared AOT regular comparator.
    #[test]
    fn x86_64_eval_key_sort_uses_native_regular_comparator() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        let body = body_of(&asm, "__elephc_eval_value_regular_key_compare");
        assert!(body.contains("call __rt_mixed_unbox"), "{body}");
        assert!(body.contains("call __rt_key_compare_regular"), "{body}");
    }

    /// Verifies relational and spaceship eval wrappers share PHP's tag-aware ordering ABI.
    #[test]
    fn eval_ordering_wrappers_use_php_compare_on_both_targets() {
        for (target, call, cast) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "bl __rt_php_compare",
                "bl __rt_mixed_cast_float",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "call __rt_php_compare",
                "call __rt_mixed_cast_float",
            ),
        ] {
            let asm = emit_for(target);
            for label in ["__elephc_eval_value_compare", "__elephc_eval_value_spaceship"] {
                let body = body_of(&asm, label);
                let ordering_body = body
                    .split("__elephc_eval_value_compare_eq:")
                    .next()
                    .expect("split yields the ordering wrapper prefix");
                assert!(body.contains(call), "{label} must use PHP ordering on {target:?}:\n{body}");
                assert!(
                    !ordering_body.contains(cast),
                    "{label} must not erase runtime tags through float casting on {target:?}:\n{body}"
                );
            }
        }

        let x86_64 = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        let compare = body_of(&x86_64, "__elephc_eval_value_compare");
        let compare_prefix = compare
            .split("__elephc_eval_value_compare_eq:")
            .next()
            .expect("split yields the x86_64 ordering wrapper prefix");
        assert!(compare.contains("mov r10, rax"), "{compare}");
        assert!(compare.contains("mov rcx, QWORD PTR [rbp - 24]"), "{compare}");
        assert!(
            !compare_prefix.contains("mov r10, QWORD PTR [rbp - 24]"),
            "the x86_64 opcode dispatch must preserve the ordering result:\n{compare}"
        );
    }

    /// Ensures eval fatals bypass warning suppression, write stderr, and exit 255 on each ABI.
    #[test]
    fn eval_fatal_wrapper_terminates_on_both_targets() {
        for (target, stderr_fd, exit_status) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "mov x0, #2",
                "mov x0, #255",
            ),
            (
                Target::new(Platform::Linux, Arch::AArch64),
                "mov x0, #2",
                "mov x0, #255",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "mov edi, 2",
                "mov edi, 255",
            ),
        ] {
            let asm = emit_for(target);
            let body = body_of(&asm, "__elephc_eval_fatal");
            assert!(body.contains(stderr_fd), "fatal must select stderr on {target:?}:\n{body}");
            assert!(
                body.contains(exit_status),
                "fatal must exit with status 255 on {target:?}:\n{body}"
            );
        }
    }

    /// PHP clone and eval register completed native sources before the new box exposes the copy.
    #[test]
    fn boxed_runtime_clone_registers_completed_native_sources_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for enabled in [false, true] {
                let mut emitter = Emitter::new(target);
                emit_object_clone_shallow_runtime(&mut emitter, enabled);
                let asm = emitter.output();
                let bind = asm.find("__rt_reference_sources_bind_object");
                assert_eq!(bind.is_some(), enabled, "{name}: ordinary clones keep no registry dependency");
                if let Some(bind) = bind {
                    let copy = asm.find("__rt_hash_clone_shallow").unwrap();
                    let boxing = if target.arch == Arch::AArch64 { "mov x0, #24" }
                        else { "mov rax, 24" };
                    let boxed = asm[bind..].find(boxing).unwrap() + bind;
                    assert!(copy < bind && bind < boxed, "{name}: register all initialized clone cells");
                }
            }
        }
    }

    /// Returns the instruction lines following `label` up to the next exported helper.
    ///
    /// `label_c_global` emits `.globl <sym>` immediately before each wrapper's label, so
    /// the next `.globl` is where this wrapper's body ends. Splitting on a BLANK line
    /// would not work — the bridge emits none between wrappers — and would silently hand
    /// back the whole remainder of the file, making every negative assertion below
    /// vacuous: `mov x2, xzr` from the very next wrapper would satisfy it.
    fn body_of<'a>(asm: &'a str, label: &str) -> &'a str {
        let marker = format!("{label}:\n");
        let body = asm
            .split(&marker)
            .nth(1)
            .unwrap_or_else(|| panic!("missing {label} in emitted assembly:\n{asm}"));
        let body = body.split("\n.globl ").next().expect("split yields a first segment");
        assert!(
            !body.is_empty(),
            "isolated an empty body for {label}; the emitter's helper separator changed"
        );
        body
    }
}

#[cfg(test)]
mod memoir_ownership_tests;
